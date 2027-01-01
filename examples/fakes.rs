//! For tests/run.py: programs in the tray, a player, a NetworkManager, a BlueZ and power profiles that only pretend, on the buses that the
//! environment names. What they are asked to do goes to standard output.

#![allow(clippy::needless_pass_by_value, clippy::type_complexity)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use zbus::blocking::{connection::Builder, Connection};
use zbus::message::Header;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, interface, Message, ObjectServer};

type Props = HashMap<String, OwnedValue>;

fn path(p: impl Into<String>) -> OwnedObjectPath {
    ObjectPath::try_from(p.into()).unwrap().into()
}

fn own<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    v.into().try_into().unwrap()
}

// ---- the tray -----------------------------------------------------------------------------------

struct Item(&'static str);

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, _x: i32, _y: i32) -> fdo::Result<()> {
        println!("activate {}", self.0);
        // (One that knows only its menu.)
        if self.0 == "Mail" {
            return Err(fdo::Error::UnknownMethod("no".into()));
        }
        Ok(())
    }
    fn scroll(&self, delta: i32, orientation: &str) {
        println!("scroll {delta} {orientation}");
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "chrome_status_icon_1"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        if self.0 == "Radio" {
            self.0
        } else {
            ""
        }
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        (String::new(), Vec::new(), self.0.into(), "more about it".into())
    }
    /// (Red, and see-through at its edge.)
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        if self.0 != "Radio" {
            return Vec::new();
        }
        let edge = |i: i32| (2..30).contains(&i);
        let px = (0..32 * 32).flat_map(|i| if edge(i % 32) && edge(i / 32) { [255, 255, 0, 0] } else { [0; 4] });
        vec![(32, 32, px.collect())]
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        "mail"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> String {
        std::env::var("HOME").unwrap() + "/icons"
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        path("/Menu")
    }
}

struct Menu {
    playing: bool,
}

fn line(id: i32, props: &[(&str, Value<'static>)], kids: Vec<OwnedValue>) -> OwnedValue {
    let props: Props = props.iter().map(|(k, v)| (k.to_string(), own(v.try_clone().unwrap()))).collect();
    own(Value::from((id, props, kids)))
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }
    async fn event(
        &mut self,
        id: i32,
        what: &str,
        _data: Value<'_>,
        _time: u32,
        #[zbus(signal_emitter)] e: zbus::object_server::SignalEmitter<'_>,
    ) {
        if what == "clicked" {
            println!("chosen {id}");
        }
        if id == 1 && what == "clicked" {
            self.playing = !self.playing;
            let _ = Self::layout_updated(&e, 2, 0).await;
        }
    }
    fn get_layout(&self, _parent: i32, _depth: i32, _names: Vec<String>) -> (u32, (i32, Props, Vec<OwnedValue>)) {
        let label = |s: &'static str| ("label", Value::from(s));
        let more = vec![line(5, &[label("Loud")], vec![]), line(6, &[label("_Quiet")], vec![])];
        let on = ("toggle-state", Value::from(i32::from(self.playing)));
        let kids = vec![
            line(1, &[label("_Play"), ("toggle-type", Value::from("checkmark")), on], vec![]),
            line(2, &[("type", Value::from("separator"))], vec![]),
            line(3, &[label("Not now"), ("enabled", Value::from(false))], vec![]),
            line(4, &[label("Sound"), ("children-display", Value::from("submenu"))], more),
            line(7, &[label("Hidden"), ("visible", Value::from(false))], vec![]),
        ];
        (1, (0, Props::new(), kids))
    }
    #[zbus(signal)]
    async fn layout_updated(e: &zbus::object_server::SignalEmitter<'_>, revision: u32, parent: i32)
        -> zbus::Result<()>;
}

fn tray(name: &'static str) -> zbus::Result<Connection> {
    let bus = Builder::session()?
        .serve_at("/StatusNotifierItem", Item(name))?
        .serve_at("/Menu", Menu { playing: false })?
        .build()?;
    let watcher = "org.kde.StatusNotifierWatcher";
    while bus
        .call_method(
            Some(watcher),
            "/StatusNotifierWatcher",
            Some(watcher),
            "RegisterStatusNotifierItem",
            &("/StatusNotifierItem",),
        )
        .is_err()
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(bus)
}

// ---- NetworkManager -----------------------------------------------------------------------------

const ROOT: &str = "/org/freedesktop/NetworkManager";
static LAST: AtomicU32 = AtomicU32::new(10);

struct Manager {
    wifi: bool,
}

struct Device {
    kind: u32,
    state: u32,
    active: String,
}

struct Wireless {
    used: String,
}

struct Point {
    ssid: &'static str,
    strength: u8,
    locked: bool,
}

struct Saved {
    name: String,
    kind: &'static str,
}

struct Active {
    name: String,
    kind: &'static str,
    saved: String,
    state: u32,
}

/// How connecting goes, after a moment.
#[derive(Clone, Copy, PartialEq)]
enum Goes {
    Well,
    /// It is not let in.
    Badly,
    NoAddress,
    /// Its device is pulled out.
    Pulled,
}

/// The tunnel wants a password that nobody saved.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// The hidden network was called by its name.
static CALLED: AtomicBool = AtomicBool::new(false);
/// Since when it scans, whether that calls the hidden network, and how many scans have ended.
static SCAN: Mutex<(Option<Instant>, bool, i64)> = Mutex::new((None, false, 0));

fn scan() -> MutexGuard<'static, (Option<Instant>, bool, i64)> {
    let mut s = SCAN.lock().unwrap();
    if s.0.is_some_and(|t| t.elapsed().as_millis() > 700) {
        CALLED.fetch_or(s.1, Relaxed);
        *s = (None, false, s.2 + 1);
    }
    s
}

async fn activate(s: &ObjectServer, saved: &str, name: String, kind: &'static str, goes: Goes) -> OwnedObjectPath {
    let at = format!("{ROOT}/ActiveConnection/{}", LAST.fetch_add(1, Relaxed));
    let _ = s.at(at.as_str(), Active { name: name.clone(), kind, saved: saved.into(), state: 1 }).await;
    if kind == "802-11-wireless" {
        // (What it was connected to, or about to be, is over.)
        let device = s.interface::<_, Device>(format!("{ROOT}/Devices/2")).await.unwrap();
        let before = device.get().await.active.clone();
        let _ = s.remove::<Active, _>(before.as_str()).await;
        let point = match name.as_str() {
            "Café" => "3",
            "Cellar" => "5",
            "School" => "6",
            _ => "1",
        };
        set_wifi(s, &at, point).await;
    }
    let (server, there) = (s.clone(), at.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        zbus::block_on(async {
            if kind == "802-11-wireless" {
                let d = server.interface::<_, Device>(format!("{ROOT}/Devices/2")).await.unwrap();
                d.get_mut().await.state = if goes == Goes::Badly { 60 } else { 70 };
                std::thread::sleep(Duration::from_millis(300));
            }
            let Ok(a) = server.interface::<_, Active>(there.as_str()).await else { return };
            a.get_mut().await.state = if goes == Goes::Well { 2 } else { 4 };
            let _ = a.get().await.state_changed(a.signal_emitter()).await;
            if goes == Goes::Pulled {
                let _ = server.remove::<Wireless, _>(format!("{ROOT}/Devices/2")).await;
                let _ = server.remove::<Device, _>(format!("{ROOT}/Devices/2")).await;
            } else if goes != Goes::Well {
                set_wifi(&server, "/", "/").await;
            }
        });
    });
    path(at)
}

async fn set_wifi(s: &ObjectServer, active: &str, point: &str) {
    let d = s.interface::<_, Device>(format!("{ROOT}/Devices/2")).await.unwrap();
    d.get_mut().await.active = active.into();
    d.get_mut().await.state = if active == "/" { 30 } else { 50 };
    let _ = d.get().await.active_connection_changed(d.signal_emitter()).await;
    let w = s.interface::<_, Wireless>(format!("{ROOT}/Devices/2")).await.unwrap();
    w.get_mut().await.used = if point == "/" { "/".into() } else { format!("{ROOT}/AccessPoint/{point}") };
    let _ = w.get().await.active_access_point_changed(w.signal_emitter()).await;
}

#[interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    async fn activate_connection(
        &self,
        connection: ObjectPath<'_>,
        _device: ObjectPath<'_>,
        _point: ObjectPath<'_>,
        #[zbus(object_server)] s: &ObjectServer,
    ) -> fdo::Result<OwnedObjectPath> {
        let Ok(c) = s.interface::<_, Saved>(&connection).await else { return Err(fdo::Error::Failed("no".into())) };
        let (name, kind) = (c.get().await.name.clone(), c.get().await.kind);
        println!("connect {name}");
        let goes = if kind == "vpn" && BROKEN.load(Relaxed) { Goes::Badly } else { Goes::Well };
        Ok(activate(s, &connection, name, kind, goes).await)
    }
    fn get_permissions(&self) -> HashMap<String, String> {
        [("org.freedesktop.NetworkManager.settings.modify.system".to_string(), "auth".to_string())].into()
    }
    async fn add_and_activate_connection(
        &self,
        settings: HashMap<String, Props>,
        _device: ObjectPath<'_>,
        point: ObjectPath<'_>,
        #[zbus(object_server)] s: &ObjectServer,
    ) -> fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
        let ssid = s.interface::<_, Point>(&point).await?.get().await.ssid;
        let of = |part: &str, name: &str| settings.get(part).and_then(|p| p.get(name)?.downcast_ref::<String>().ok());
        let mut password = of("802-11-wireless-security", "psk");
        if of("802-11-wireless-security", "key-mgmt").as_deref() == Some("wpa-eap") {
            let all = ["identity", "password", "phase2-auth", "domain-suffix-match"].map(|n| of("802-1x", n));
            password.clone_from(&all[1]);
            let has = |n: &str| settings.get("802-1x").is_some_and(|p| p.contains_key(n));
            let (system, file) = (has("system-ca-certs"), has("ca-cert"));
            println!("login {} system={system} file={file}", all.map(|a| a.unwrap_or("-".into())).join(" "));
        }
        // (Not allowed to save it for everybody: it has to say whose it is.)
        if settings.get("connection").is_none_or(|c| !c.contains_key("permissions")) {
            return Err(fdo::Error::AccessDenied("for everybody".into()));
        }
        if settings.get("802-11-wireless").is_some_and(|w| w.contains_key("hidden") && w.contains_key("ssid")) {
            println!("as hidden");
        }
        println!("new {ssid} {}", password.as_deref().unwrap_or("-"));
        let saved = format!("{ROOT}/Settings/{}", LAST.fetch_add(1, Relaxed));
        s.at(saved.as_str(), Saved { name: ssid.into(), kind: "802-11-wireless" }).await?;
        let goes = match password.as_deref() {
            None | Some("correct horse") => Goes::Well,
            Some("lost") => Goes::NoAddress,
            Some("gone") => Goes::Pulled,
            _ => Goes::Badly,
        };
        let a = activate(s, &saved, ssid.into(), "802-11-wireless", goes).await;
        Ok((path(saved), a))
    }
    async fn deactivate_connection(&self, active: ObjectPath<'_>, #[zbus(object_server)] s: &ObjectServer) {
        println!("disconnect");
        let _ = s.remove::<Active, _>(&active).await;
        set_wifi(s, "/", "/").await;
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        70
    }
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        self.wifi
    }
    #[zbus(property)]
    fn set_wireless_enabled(&mut self, on: bool) {
        println!("wifi {on}");
        self.wifi = on;
    }
}

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        self.kind
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }
    #[zbus(property)]
    fn interface(&self) -> &str {
        if self.kind == 1 {
            "enp5s0"
        } else {
            "wlan0"
        }
    }
    #[zbus(property)]
    fn active_connection(&self) -> OwnedObjectPath {
        path(self.active.clone())
    }
}

#[interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    fn request_scan(&self, options: Props) {
        println!("scan");
        let mut scan = scan();
        if scan.0.is_some() {
            // (As the real one: this is forgotten.)
            return;
        }
        *scan = (Some(Instant::now()), false, scan.2);
        if let Some(names) = options.get("ssids").and_then(|n| Vec::<Vec<u8>>::try_from(n.try_clone().ok()?).ok()) {
            println!("call {}", String::from_utf8_lossy(&names[0]));
            scan.1 = names[0] == b"Cellar";
        }
    }
    #[zbus(property)]
    fn last_scan(&self) -> i64 {
        scan().2
    }
    #[zbus(property)]
    fn access_points(&self) -> Vec<OwnedObjectPath> {
        drop(scan());
        [1, 2, 3, 4, 6]
            .into_iter()
            .chain(CALLED.load(Relaxed).then_some(5))
            .map(|i| path(format!("{ROOT}/AccessPoint/{i}")))
            .collect()
    }
    #[zbus(property)]
    fn active_access_point(&self) -> OwnedObjectPath {
        path(self.used.clone())
    }
}

#[interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl Point {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        self.ssid.into()
    }
    #[zbus(property)]
    fn strength(&self) -> u8 {
        self.strength
    }
    #[zbus(property)]
    fn flags(&self) -> u32 {
        u32::from(self.locked)
    }
    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        if self.ssid == "School" {
            0x288
        } else if self.locked {
            0x188
        } else {
            0
        }
    }
}

#[interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Saved {
    fn get_settings(&self) -> HashMap<String, Props> {
        let text = |s: &str| own(s.to_string());
        let mut all = HashMap::from([(
            "connection".into(),
            Props::from([("id".into(), text(&self.name)), ("type".into(), text(self.kind))]),
        )]);
        if self.kind == "802-11-wireless" {
            let ssid = own(Value::from(self.name.clone().into_bytes()));
            all.insert(self.kind.into(), Props::from([("ssid".into(), ssid)]));
        }
        all
    }
    async fn delete(&self, #[zbus(object_server)] s: &ObjectServer, #[zbus(header)] h: Header<'_>) {
        println!("forget {}", self.name);
        let (s, at) = (s.clone(), h.path().unwrap().to_owned());
        std::thread::spawn(move || zbus::block_on(async { s.remove::<Self, _>(at).await.map(drop) }));
    }
    #[zbus(property)]
    fn unsaved(&self) -> bool {
        false
    }
}

#[interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn id(&self) -> &str {
        &self.name
    }
    #[zbus(property, name = "Type")]
    fn kind(&self) -> &str {
        self.kind
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.state
    }
    #[zbus(property)]
    fn connection(&self) -> OwnedObjectPath {
        path(self.saved.clone())
    }
}

fn network() -> zbus::Result<Connection> {
    let point = |ssid, strength, locked| Point { ssid, strength, locked };
    let saved = |name: &str, kind| Saved { name: name.into(), kind };
    let ap = |i| format!("{ROOT}/AccessPoint/{i}");
    Builder::system()?
        .serve_at("/org/freedesktop", fdo::ObjectManager)?
        .serve_at(ROOT, Manager { wifi: true })?
        .serve_at(format!("{ROOT}/Devices/1"), Device { kind: 1, state: 20, active: "/".into() })?
        .serve_at(format!("{ROOT}/Devices/2"), Device { kind: 2, state: 30, active: "/".into() })?
        .serve_at(format!("{ROOT}/Devices/2"), Wireless { used: "/".into() })?
        .serve_at(ap(1), point("Home", 80, true))?
        .serve_at(ap(2), point("Home", 30, true))?
        .serve_at(ap(3), point("Café", 60, false))?
        .serve_at(ap(4), point("Neighbour", 40, true))?
        .serve_at(ap(5), point("Cellar", 70, true))?
        .serve_at(ap(6), point("School", 50, true))?
        .serve_at(format!("{ROOT}/Settings/1"), saved("Neighbour", "802-11-wireless"))?
        .serve_at(format!("{ROOT}/Settings/2"), saved("Work", "vpn"))?
        .name("org.freedesktop.NetworkManager")?
        .build()
}

// ---- BlueZ --------------------------------------------------------------------------------------

struct Agents(String);

#[interface(name = "org.bluez.AgentManager1")]
impl Agents {
    fn register_agent(&mut self, _path: ObjectPath<'_>, _can: &str, #[zbus(header)] h: Header<'_>) {
        self.0 = h.sender().unwrap().to_string();
    }
    fn request_default_agent(&self, _path: ObjectPath<'_>) {}
}

struct Adapter {
    on: bool,
}

#[interface(name = "org.bluez.Adapter1")]
impl Adapter {
    fn start_discovery(&self) {
        println!("search");
    }
    fn stop_discovery(&self) {
        println!("search no more");
    }
    async fn remove_device(&self, device: ObjectPath<'_>, #[zbus(object_server)] s: &ObjectServer) {
        println!("remove");
        let _ = s.remove::<Thing, _>(&device).await;
    }
    #[zbus(property)]
    fn powered(&self) -> bool {
        self.on
    }
    #[zbus(property)]
    fn set_powered(&mut self, on: bool) {
        println!("bluetooth {on}");
        self.on = on;
    }
}

struct Thing {
    name: &'static str,
    paired: AtomicBool,
    connected: bool,
}

const AGENT: &str = "org.bluez.Agent1";

#[interface(name = "org.bluez.Device1")]
impl Thing {
    // (Not `&mut self`: who is asked wants to know its name meanwhile.)
    async fn pair(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(object_server)] s: &ObjectServer,
        #[zbus(header)] h: Header<'_>,
        #[zbus(signal_emitter)] e: zbus::object_server::SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let agent = s.interface::<_, Agents>("/org/bluez").await?.get().await.0.clone();
        let me = h.path().unwrap().to_owned();
        let ask = |method, body: Message| async move {
            bus.call_method(
                Some(agent.as_str()),
                "/org/undrscores/oblong/bluetooth",
                Some(AGENT),
                method,
                &body.body().deserialize::<(ObjectPath, u32)>()?,
            )
            .await
        };
        let body = Message::method_call("/", "x")?.build(&(me, 1234u32))?;
        if ask("RequestConfirmation", body).await.is_err() {
            println!("refused");
            return Err(fdo::Error::AuthFailed("Authentication Rejected".into()));
        }
        println!("paired");
        self.paired.store(true, Relaxed);
        let _ = self.paired_changed(&e).await;
        Ok(())
    }
    async fn connect(&mut self, #[zbus(signal_emitter)] e: zbus::object_server::SignalEmitter<'_>) {
        println!("connect {}", self.name);
        self.connected = true;
        let _ = self.connected_changed(&e).await;
    }
    async fn disconnect(&mut self, #[zbus(signal_emitter)] e: zbus::object_server::SignalEmitter<'_>) {
        println!("disconnect {}", self.name);
        self.connected = false;
        let _ = self.connected_changed(&e).await;
    }
    #[zbus(property)]
    fn name(&self) -> &str {
        self.name
    }
    #[zbus(property)]
    fn alias(&self) -> &str {
        self.name
    }
    #[zbus(property)]
    fn paired(&self) -> bool {
        self.paired.load(Relaxed)
    }
    #[zbus(property)]
    fn connected(&self) -> bool {
        self.connected
    }
    #[zbus(property)]
    fn trusted(&self) -> bool {
        self.paired.load(Relaxed)
    }
    #[zbus(property)]
    fn set_trusted(&mut self, _on: bool) {}
    #[zbus(property, name = "RSSI")]
    fn rssi(&self) -> i16 {
        -50
    }
}

struct Battery;

#[interface(name = "org.bluez.Battery1")]
impl Battery {
    #[zbus(property)]
    fn percentage(&self) -> u8 {
        9
    }
}

fn bluetooth() -> zbus::Result<Connection> {
    let at = |i| format!("/org/bluez/hci0/dev_{i}");
    Builder::system()?
        .serve_at("/", fdo::ObjectManager)?
        .serve_at("/org/bluez", Agents(String::new()))?
        .serve_at("/org/bluez/hci0", Adapter { on: true })?
        .serve_at(at(1), Thing { name: "Trackpad", paired: true.into(), connected: false })?
        .serve_at(at(1), Battery)?
        .serve_at(at(2), Thing { name: "Headphones", paired: false.into(), connected: false })?
        .name("org.bluez")?
        .build()
}

// ---- a player, and power-profiles-daemon --------------------------------------------------------

struct Player {
    playing: bool,
    song: u32,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    async fn play_pause(&mut self, #[zbus(signal_emitter)] e: zbus::object_server::SignalEmitter<'_>) {
        println!("player PlayPause");
        self.playing = !self.playing;
        let _ = self.playback_status_changed(&e).await;
    }
    async fn next(&mut self, #[zbus(signal_emitter)] e: zbus::object_server::SignalEmitter<'_>) {
        println!("player Next");
        self.song += 1;
        let _ = self.metadata_changed(&e).await;
    }
    fn previous(&self) {
        println!("player Previous");
    }
    #[zbus(property)]
    fn playback_status(&self) -> &str {
        if self.playing {
            "Playing"
        } else {
            "Paused"
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> Props {
        let artist = vec!["Someone".to_string(), "Else".into()];
        Props::from([("xesam:title".into(), own(format!("Song {}", self.song))), ("xesam:artist".into(), own(artist))])
    }
}

/// The one chosen, and the one that somebody holds.
struct Profiles(String, Option<String>);

#[interface(name = "net.hadess.PowerProfiles")]
impl Profiles {
    #[zbus(property)]
    fn active_profile(&self) -> &str {
        self.1.as_ref().unwrap_or(&self.0)
    }
    fn hold_profile(&mut self, profile: String, _reason: &str, who: &str) -> u32 {
        println!("{who} holds {profile}");
        self.1 = Some(profile);
        7
    }
    fn release_profile(&mut self, cookie: u32) {
        println!("released {cookie}");
        self.1 = None;
    }
    #[zbus(property)]
    fn set_active_profile(&mut self, to: String) {
        println!("profile {to}");
        self.0 = to;
    }
    #[zbus(property)]
    fn profiles(&self) -> Vec<Props> {
        ["power-saver", "balanced", "performance"].map(|p| Props::from([("Profile".into(), own(p))])).to_vec()
    }
}

fn others() -> zbus::Result<(Connection, Connection)> {
    let player = Builder::session()?
        .serve_at("/org/mpris/MediaPlayer2", Player { playing: true, song: 1 })?
        .name("org.mpris.MediaPlayer2.fake")?
        .build()?;
    let profiles = Builder::system()?
        .serve_at("/net/hadess/PowerProfiles", Profiles("balanced".into(), None))?
        .name("net.hadess.PowerProfiles")?
        .build()?;
    Ok((player, profiles))
}

fn main() -> zbus::Result<()> {
    let _all = (tray("Radio")?, tray("Mail")?, network()?, others()?);
    let mut blue = Some(bluetooth()?);
    println!("ready");
    // What is to go wrong.
    for line in std::io::stdin().lines().map_while(Result::ok) {
        match line.as_str() {
            "restart bluetooth" => {
                drop(blue.take());
                blue = Some(bluetooth()?);
            }
            "break vpn" => BROKEN.store(true, Relaxed),
            _ => println!("what is {line}?"),
        }
    }
    loop {
        std::thread::park();
    }
}

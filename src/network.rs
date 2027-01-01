//! The network, as NetworkManager has it: what is connected, which wireless networks there are, and connecting to them.
//! A thread of its own, because the bus can be slow.

use std::collections::HashMap;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use crate::objects::{get, path, plain, Objects, Props, Service};
use crate::pam::Secret;

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings.Connection";
/// A part of how a network is set up.
const SECURITY: &str = "802-11-wireless-security";

/// While the list is open: how often to look for networks.
const SCAN: Duration = Duration::from_secs(12);
/// How long to call a network that hides, and how often.
const CALL: Duration = Duration::from_secs(75);
const SCANS: u32 = 3;
/// Those that were called: they look like any other after that, but have to be set up as hidden.
static HIDDEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Active connections that we ended, and whether they were on: what waits for one of them is not to say that it failed.
static ENDED: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
/// How long a new connection may take.
const PATIENCE: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Is {
    #[default]
    Off,
    Connecting,
    On,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lock {
    Open,
    Password,
    /// WPA3, which has its own name for how a password is used.
    Sae,
    /// With more than a password: a school, an office.
    Account,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Wired,
    Wifi { strength: u8, lock: Lock },
    Vpn,
}

/// How a name and a password get to the server of a school or an office.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Way {
    #[default]
    Peap,
    TtlsPap,
    TtlsMschap,
}

impl Way {
    pub fn name(self) -> &'static str {
        match self {
            Self::Peap => "PEAP, MSCHAPv2",
            Self::TtlsPap => "TTLS, PAP",
            Self::TtlsMschap => "TTLS, MSCHAPv2",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Peap => Self::TtlsPap,
            Self::TtlsPap => Self::TtlsMschap,
            Self::TtlsMschap => Self::Peap,
        }
    }
}

/// How to know that it is their server. Anybody can give a network the same name, and would get the password.
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Check {
    /// Its certificate is from somebody whom the system trusts.
    #[default]
    System,
    /// From whoever has this one.
    File(String),
    Nothing,
}

/// What such a network wants.
#[derive(Default)]
pub struct Login {
    pub user: String,
    pub password: Secret,
    pub way: Way,
    pub check: Check,
    /// Typed; None: what comes after the @.
    pub server: Option<String>,
}

impl Login {
    pub fn server(&self) -> &str {
        self.server.as_deref().unwrap_or_else(|| self.user.rsplit_once('@').map_or("", |u| u.1))
    }

    /// For the thread; this one stays, to be made right.
    pub fn copy(&self) -> Self {
        let mut password = Secret::new();
        self.password.text().chars().for_each(|c| password.push(c));
        Self {
            user: self.user.clone(),
            password,
            way: self.way,
            check: self.check.clone(),
            server: self.server.clone(),
        }
    }

    /// Why it cannot be tried like this.
    pub fn lacks(&self) -> Option<String> {
        if self.user.is_empty() {
            return Some(t!("it needs your user name").into());
        }
        if self.password.letters() == 0 {
            return Some(t!("it needs your password").into());
        }
        match &self.check {
            // (Somebody else has a certificate that the system trusts too.)
            Check::System if self.server().is_empty() => {
                Some(t!("it needs the name of the server: the school or office has it on its site").into())
            }
            Check::File(f) if !std::path::Path::new(f).is_file() => Some(t!("there is no file {}", f)),
            _ => None,
        }
    }

    /// In NetworkManager's words.
    fn settings(&self) -> Props {
        let (eap, inner) = match self.way {
            Way::Peap => ("peap", "mschapv2"),
            Way::TtlsPap => ("ttls", "pap"),
            Way::TtlsMschap => ("ttls", "mschapv2"),
        };
        let mut all = Props::from([
            ("eap".into(), own(vec![eap])),
            ("identity".into(), own(self.user.as_str())),
            ("password".into(), own(self.password.text())),
            ("phase2-auth".into(), own(inner)),
        ]);
        match &self.check {
            Check::System => drop(all.insert("system-ca-certs".into(), own(true))),
            // (Bytes, with a 0 at the end.)
            Check::File(f) => drop(all.insert("ca-cert".into(), own(format!("file://{f}\0").into_bytes()))),
            Check::Nothing => return all,
        }
        if !self.server().is_empty() {
            all.insert("domain-suffix-match".into(), own(self.server()));
        }
        all
    }
}

fn own<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    v.into().try_to_owned().expect("no file descriptor")
}

#[derive(Clone, PartialEq, Debug)]
pub struct Net {
    pub kind: Kind,
    pub name: String,
    pub is: Is,
    /// NetworkManager's names for things: how it is set up, if it is; the device; the access point; the connection.
    saved: Option<String>,
    device: Option<String>,
    point: Option<String>,
    active: Option<String>,
    /// It does not say its name: that has to be asked for.
    hidden: bool,
}

impl Net {
    pub fn known(&self) -> bool {
        self.saved.is_some()
    }

    /// A cable is in it, or it needs none.
    pub fn ready(&self) -> bool {
        self.device.is_some() || self.kind == Kind::Vpn
    }

    pub fn same(&self, other: &Self) -> bool {
        self.name == other.name && std::mem::discriminant(&self.kind) == std::mem::discriminant(&other.kind)
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    /// Whether wireless networks are on, if the computer has any.
    pub wifi: Option<bool>,
    pub is: Is,
    pub nets: Vec<Net>,
}

impl State {
    /// For the bar: what is worth knowing. Nothing for a cable that works.
    pub fn short(&self) -> String {
        let on = |f: fn(&Kind) -> bool| self.nets.iter().filter(move |n| n.is == Is::On && f(&n.kind));
        let mut words: Vec<&str> = on(|k| matches!(k, Kind::Wifi { .. })).map(|n| n.name.as_str()).collect();
        words.extend(on(|k| *k == Kind::Vpn).map(|n| n.name.as_str()));
        match self.is {
            Is::Off => t!("offline").into(),
            Is::Connecting if words.is_empty() => t!("connecting").into(),
            _ => words.join("  "),
        }
    }
}

pub enum Do {
    /// Somebody looks at the list, or no longer.
    Look(bool),
    Wifi(bool),
    Connect(Box<Net>, Option<Secret>),
    Login(Box<Net>, Box<Login>),
    /// Look for the wireless network that has this name and does not say so.
    Find(String),
    Disconnect(Box<Net>),
    Forget(Box<Net>),
}

pub enum Event {
    /// None: NetworkManager does not run.
    State(Option<State>),
    /// This did not work, and why. The password was wrong, or likely so: true.
    Failed(Box<Net>, String, bool),
    /// The hidden one, and whether it has answered.
    Found(Box<Net>, bool),
}

enum Job {
    Changed,
    Do(Do),
}

/// To ask for things.
pub struct Network(mpsc::Sender<Job>);

impl Network {
    pub fn ask(&self, d: Do) {
        let _ = self.0.send(Job::Do(d));
    }
}

pub fn start(to: Sender<Event>) -> Network {
    let (jobs, work) = mpsc::channel();
    let signals = jobs.clone();
    std::thread::spawn(move || {
        // (No bus at all: there is nothing to say, the list just is not there.)
        let news = |m: zbus::Message| (m.message_type() == zbus::message::Type::Signal).then_some(Job::Changed);
        if let Ok(s) = Service::connect(NM, "/org/freedesktop", signals, news) {
            serve(&s, &work, &to);
        }
    });
    Network(jobs)
}

/// Signals come in dozens: what comes this soon after the first one is looked at together.
const TOGETHER: Duration = Duration::from_millis(80);

/// The next job of those that come together. (Not "until it is quiet": among many devices it never is.)
pub fn soon<J>(work: &mpsc::Receiver<J>, until: Instant) -> Option<J> {
    work.recv_timeout(until.saturating_duration_since(Instant::now())).ok()
}

pub fn together() -> Instant {
    Instant::now() + TOGETHER
}

fn serve(s: &Service, work: &mpsc::Receiver<Job>, to: &Sender<Event>) {
    let (mut looking, mut scanned, mut said) = (false, None::<Instant>, None);
    let mut next = Some(Job::Changed);
    loop {
        let until = together();
        while let Some(job) = next {
            match job {
                Job::Changed => (),
                Job::Do(Do::Look(on)) => looking = on,
                Job::Do(d) => {
                    let (s, to) = (s.clone(), to.clone());
                    // (polkit may ask for a password first, and connecting takes its time.)
                    std::thread::spawn(move || act(&s, d, &to));
                }
            }
            next = soon(work, until);
        }
        let state = s.runs().and_then(|_| s.objects().ok()).map(|o| read(s, &o, looking));
        if looking && scanned.is_none_or(|t| t.elapsed() >= SCAN) {
            scanned = Some(Instant::now());
            if let Ok(o) = s.objects() {
                for (device, _) in o.with(WIRELESS) {
                    let _ = s.call(device, WIRELESS, "RequestScan", &(HashMap::<&str, Value>::new(),));
                }
            }
        }
        if said.as_ref() != Some(&state) {
            if to.send(Event::State(state.clone())).is_err() {
                return;
            }
            said = Some(state);
        }
        next = match work.recv_timeout(if looking { SCAN } else { Duration::from_secs(3600) }) {
            Ok(j) => Some(j),
            Err(mpsc::RecvTimeoutError::Timeout) => Some(Job::Changed),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
    }
}

/// How a saved connection is called, of what type it is, and which wireless network it is for.
struct Saved {
    path: String,
    name: String,
    kind: String,
    ssid: String,
}

fn saved(s: &Service, o: &Objects) -> Vec<Saved> {
    let one = |path: &str| {
        let answer = s.call(path, SETTINGS, "GetSettings", &()).ok()?;
        let all = answer.body().deserialize::<HashMap<String, Props>>().ok()?;
        let c = all.get("connection")?;
        let ssid = all.get("802-11-wireless").and_then(|w| get::<Vec<u8>>(w, "ssid")).unwrap_or_default();
        Some(Saved {
            path: path.into(),
            name: get(c, "id")?,
            kind: get(c, "type")?,
            ssid: String::from_utf8_lossy(&ssid).into(),
        })
    };
    o.with(SETTINGS).filter_map(|(path, _)| one(path)).collect()
}

fn is(p: &Props) -> Is {
    match get::<u32>(p, "State") {
        Some(1) => Is::Connecting,
        Some(2) => Is::On,
        _ => Is::Off,
    }
}

fn lock(p: &Props) -> Lock {
    let of = |name| get::<u32>(p, name).unwrap_or(0);
    let keys = of("WpaFlags") | of("RsnFlags");
    match keys {
        // (An open network can still encrypt: "OWE".)
        0 if of("Flags") & 1 == 0 => Lock::Open,
        _ if keys & 0x200 != 0 && keys & 0x500 == 0 => Lock::Account,
        _ if keys & 0x400 != 0 && keys & 0x100 == 0 => Lock::Sae,
        _ if keys & 0x500 == 0 && keys & 0x1800 != 0 => Lock::Open,
        _ => Lock::Password,
    }
}

fn read(s: &Service, o: &Objects, all: bool) -> State {
    let root = o.get(ROOT, NM);
    let online = match root.and_then(|r| get::<u32>(r, "State")).unwrap_or(0) {
        40 => Is::Connecting,
        n if n >= 50 => Is::On,
        _ => Is::Off,
    };
    let radios = o.with(WIRELESS).next().is_some();
    let wifi = root.filter(|_| radios).and_then(|r| get::<bool>(r, "WirelessEnabled"));
    let saved = if all { saved(s, o) } else { Vec::new() };
    let mut nets = Vec::new();
    // What is connected, by the device or by its setup.
    let active: Vec<(&str, &Props)> = o.with(ACTIVE).collect();
    let kind = |p: &Props| get::<String>(p, "Type").unwrap_or_default();
    let vpn = |kind: &str| matches!(kind, "vpn" | "wireguard");

    for (device, d) in o.with(DEVICE).filter(|(_, d)| get::<u32>(d, "DeviceType") == Some(1)) {
        // (State 10: not NetworkManager's business; 20: no cable. What a virtual machine or a container has is no news.)
        let state = get::<u32>(d, "State").unwrap_or(0);
        let driver = get::<String>(d, "Driver").unwrap_or_default();
        if state <= 10 || matches!(driver.as_str(), "veth" | "tun") {
            continue;
        }
        let a = path(d, "ActiveConnection").and_then(|a| Some((a.clone(), o.get(&a, ACTIVE)?)));
        let name = get::<String>(d, "Interface").unwrap_or_default();
        nets.push(Net {
            kind: Kind::Wired,
            name: t!("Cable {}", name),
            is: a.as_ref().map_or(Is::Off, |a| is(a.1)),
            saved: a.as_ref().and_then(|a| path(a.1, "Connection")),
            device: (state > 20).then(|| device.into()),
            point: None,
            active: a.map(|a| a.0),
            hidden: false,
        });
    }

    for (device, w) in o.with(WIRELESS) {
        let on = o.get(device, DEVICE).and_then(|d| path(d, "ActiveConnection"));
        let on = on.and_then(|a| Some((a.clone(), o.get(&a, ACTIVE)?)));
        let used = path(w, "ActiveAccessPoint");
        let points = get::<Vec<OwnedObjectPath>>(w, "AccessPoints").unwrap_or_default();
        for p in points {
            let Some(a) = o.get(p.as_str(), POINT) else { continue };
            let ssid = String::from_utf8_lossy(&get::<Vec<u8>>(a, "Ssid").unwrap_or_default()).into_owned();
            let here = used.as_deref() == Some(p.as_str());
            // (One without a name is hidden; and the list is only read when somebody looks.)
            if ssid.is_empty() || !(here || all) {
                continue;
            }
            let on = on.as_ref().filter(|_| here);
            let known = saved.iter().find(|s| s.kind == "802-11-wireless" && s.ssid == ssid).map(|s| s.path.clone());
            let net = Net {
                kind: Kind::Wifi { strength: get(a, "Strength").unwrap_or(0), lock: lock(a) },
                hidden: HIDDEN.lock().unwrap().contains(&ssid),
                name: ssid,
                is: on.map_or(Is::Off, |a| is(a.1)),
                saved: on.and_then(|a| path(a.1, "Connection")).or(known),
                device: Some(device.into()),
                point: Some(p.to_string()),
                active: on.map(|a| a.0.clone()),
            };
            // A network has an access point in every corner: the one that is used counts, or the strongest.
            let rank =
                |n: &Net| (n.is != Is::Off, matches!(n.kind, Kind::Wifi { strength, .. } if strength > 0), strong(n));
            match nets.iter_mut().find(|n| n.same(&net)) {
                Some(was) if rank(&net) > rank(was) => *was = net,
                Some(_) => (),
                None => nets.push(net),
            }
        }
    }

    let up = active.iter().filter(|(_, a)| vpn(&kind(a)));
    let mut vpns: Vec<Net> = up
        .map(|(p, a)| Net {
            kind: Kind::Vpn,
            name: get(a, "Id").unwrap_or_default(),
            is: is(a),
            saved: path(a, "Connection"),
            device: None,
            point: None,
            active: Some((*p).into()),
            hidden: false,
        })
        .collect();
    for v in saved.iter().filter(|s| vpn(&s.kind)) {
        if !vpns.iter().any(|n| n.saved.as_ref() == Some(&v.path)) {
            let (name, saved) = (v.name.clone(), Some(v.path.clone()));
            vpns.push(Net {
                kind: Kind::Vpn,
                name,
                is: Is::Off,
                saved,
                device: None,
                point: None,
                active: None,
                hidden: false,
            });
        }
    }
    nets.extend(vpns);
    sort(&mut nets);
    State { wifi, is: online, nets }
}

fn strong(n: &Net) -> u8 {
    if let Kind::Wifi { strength, .. } = n.kind {
        strength
    } else {
        0
    }
}

/// Cables, wireless networks (connected, known, others by strength), tunnels.
fn sort(nets: &mut [Net]) {
    let group = |n: &Net| match n.kind {
        Kind::Wired => 0,
        Kind::Wifi { .. } => 1,
        Kind::Vpn => 2,
    };
    // (Steps of 20%: the order does not change with every breath.)
    let key = |n: &Net| (group(n), n.is == Is::Off, !n.known(), 5 - strong(n) / 20, n.name.to_lowercase());
    nets.sort_by_key(key);
}

/// ("/" is none.)
fn object(p: Option<&String>) -> ObjectPath<'_> {
    ObjectPath::try_from(p.map_or("/", |p| p)).unwrap_or_default()
}

fn act(s: &Service, d: Do, to: &Sender<Event>) {
    let (net, result) = match d {
        Do::Look(_) => return,
        Do::Find(name) => {
            let (net, heard) = find(s, name);
            let _ = to.send(Event::Found(Box::new(net), heard));
            return;
        }
        Do::Wifi(on) => {
            let _ = s.set(ROOT, NM, "WirelessEnabled", Value::from(on));
            return;
        }
        Do::Connect(net, typed) => {
            let r = connect(s, &net, typed.as_ref().map(Typed::Password).as_ref());
            (net, r)
        }
        Do::Login(net, l) => {
            let r = connect(s, &net, Some(&Typed::Login(&l)));
            (net, r)
        }
        Do::Disconnect(net) => {
            if let Some(a) = &net.active {
                ENDED.lock().unwrap().push((a.clone(), net.is == Is::On));
            }
            let path = net.active.as_deref().and_then(|a| ObjectPath::try_from(a).ok());
            let r = path.map(|p| s.call(ROOT, NM, "DeactivateConnection", &(p,)).map(drop));
            (net, r.unwrap_or(Ok(())).map_err(|e| (plain(&e), false)))
        }
        Do::Forget(net) => {
            let r = net.saved.as_ref().map(|c| s.call(c, SETTINGS, "Delete", &()).map(drop));
            (net, r.unwrap_or(Ok(())).map_err(|e| (plain(&e), false)))
        }
    };
    if let Err((why, password)) = result {
        let _ = to.send(Event::Failed(net, why, password));
    }
}

/// Calls a hidden network by its name. One that does not answer is likely locked as most are.
fn find(s: &Service, name: String) -> (Net, bool) {
    // (One that says its name is not to be set up as hidden: the computer would call it wherever it is.)
    let there = |n: &Net| strong(n) > 0 && n.name == name;
    if let Some(n) = s.objects().ok().and_then(|o| read(s, &o, true).nets.into_iter().find(there)) {
        return (n, true);
    }
    HIDDEN.lock().unwrap().push(name.clone());
    // A scan can take half a minute while there is a connection, and asking for one during another does nothing: so once
    // more after each that ends.
    let (began, mut ended, mut scans, mut device) = (Instant::now(), None, 0, None);
    while began.elapsed() < CALL {
        let Ok(o) = s.objects() else { break };
        if let Some(n) = read(s, &o, true).nets.into_iter().find(there) {
            return (n, true);
        }
        device = o.with(WIRELESS).next().map(|(d, _)| d.to_string());
        let last: Vec<_> = o.with(WIRELESS).map(|(_, w)| get::<i64>(w, "LastScan").unwrap_or(0)).collect();
        if ended.as_ref() != Some(&last) {
            scans += u32::from(ended.replace(last).is_some());
            if scans >= SCANS {
                break;
            }
            for (d, _) in o.with(WIRELESS) {
                let names = Value::from(vec![name.as_bytes().to_vec()]);
                let _ = s.call(d, WIRELESS, "RequestScan", &(HashMap::from([("ssids", names)]),));
            }
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    let kind = Kind::Wifi { strength: 0, lock: Lock::Password };
    (Net { kind, name, is: Is::Off, saved: None, device, point: None, active: None, hidden: true }, false)
}

/// A network is for everybody who uses the computer, if you may decide that without a password of your own (on NixOS: in
/// the group `networkmanager`). If not, it is for you alone, which is what this says in NetworkManager's words.
fn only_mine(s: &Service) -> Option<String> {
    let answer = s.call(ROOT, NM, "GetPermissions", &()).ok()?;
    let may = answer.body().deserialize::<HashMap<String, String>>().ok()?;
    if may.get("org.freedesktop.NetworkManager.settings.modify.system").is_none_or(|m| m == "yes") {
        return None;
    }
    let me = crate::pam::name_of(crate::pam::me()).ok()?.into_string().ok()?;
    Some(format!("user:{me}:"))
}

/// How a password is used there, in NetworkManager's words.
fn how(net: &Net) -> &'static str {
    if matches!(net.kind, Kind::Wifi { lock: Lock::Sae, .. }) {
        "sae"
    } else {
        "wpa-psk"
    }
}

/// What somebody typed for a network.
enum Typed<'a> {
    Password(&'a Secret),
    Login(&'a Login),
}

/// Another password for a network that is known. The rest of how it is set up stays: you may have changed that.
fn new_password(s: &Service, saved: &str, net: &Net, typed: &Typed) -> zbus::Result<()> {
    let answer = s.call(saved, SETTINGS, "GetSettings", &())?;
    let mut all = answer.body().deserialize::<HashMap<String, Props>>()?;
    with(&mut all, net, typed);
    s.call(saved, SETTINGS, "Update", &(all,)).map(drop)
}

fn with(all: &mut HashMap<String, Props>, net: &Net, typed: &Typed) {
    match typed {
        Typed::Password(p) => with_password(all, how(net), p.text()),
        Typed::Login(l) => {
            let security = all.entry(SECURITY.into()).or_default();
            for old in ["psk", "psk-flags"] {
                security.remove(old);
            }
            security.insert("key-mgmt".into(), own("wpa-eap"));
            all.insert("802-1x".into(), l.settings());
        }
    }
}

fn with_password(all: &mut HashMap<String, Props>, how: &str, password: &str) {
    let security = all.entry(SECURITY.into()).or_default();
    // (Who has the password: NetworkManager itself, as without this.)
    security.remove("psk-flags");
    for (name, value) in [("key-mgmt", how), ("psk", password)] {
        security.insert(name.into(), zbus::zvariant::Str::from(value).into());
    }
}

/// The error, and whether it was likely the password.
fn connect(s: &Service, net: &Net, typed: Option<&Typed>) -> Result<(), (String, bool)> {
    let failed = |e: zbus::Error| (plain(&e), false);
    let (device, point) = (object(net.device.as_ref()), object(net.point.as_ref()));
    // What the device does now ends with this.
    let get = |path: &str, of: &str, name: &str| {
        let answer = s.call(path, "org.freedesktop.DBus.Properties", "Get", &(of, name));
        answer.ok().and_then(|a| a.body().deserialize::<OwnedValue>().ok())
    };
    let state = |path: &str, of| get(path, of, "State").and_then(|v| u32::try_from(v).ok());
    if device.as_str() != "/" {
        let now = get(device.as_str(), DEVICE, "ActiveConnection").and_then(|v| OwnedObjectPath::try_from(v).ok());
        if let Some(a) = now.filter(|a| a.as_str() != "/") {
            let on = state(a.as_str(), ACTIVE) == Some(2);
            ENDED.lock().unwrap().push((a.to_string(), on));
        }
    }
    let mut fresh = None;
    let answer = if net.known() || net.kind == Kind::Wired {
        if let (Some(t), Some(saved)) = (typed, &net.saved) {
            new_password(s, saved, net, t).map_err(failed)?;
        }
        s.call(ROOT, NM, "ActivateConnection", &(object(net.saved.as_ref()), &device, &point)).map_err(failed)?
    } else {
        let mut settings: HashMap<String, Props> = HashMap::new();
        if let Some(me) = only_mine(s) {
            settings.insert("connection".into(), Props::from([("permissions".into(), own(vec![me]))]));
        }
        if net.hidden {
            let name = own(net.name.as_bytes().to_vec());
            let hidden = Props::from([("ssid".into(), name), ("hidden".into(), own(true))]);
            settings.insert("802-11-wireless".into(), hidden);
        }
        if let Some(t) = typed {
            with(&mut settings, net, t);
        }
        let a = s.call(ROOT, NM, "AddAndActivateConnection", &(settings, &device, &point)).map_err(failed)?;
        fresh = a.body().deserialize::<(OwnedObjectPath, OwnedObjectPath)>().ok();
        a
    };
    let active = match &fresh {
        Some((_, active)) => active.clone(),
        None => answer.body().deserialize::<OwnedObjectPath>().map_err(failed)?,
    };
    // Whether it works shows later.
    let until = Instant::now() + PATIENCE;
    // (From 70 on it is let in, and waits for an address. Not when that is still the network before this one.)
    let mut inside = false;
    let on = || get(device.as_str(), DEVICE, "ActiveConnection").and_then(|v| OwnedObjectPath::try_from(v).ok());
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let now = state(device.as_str(), DEVICE).is_some_and(|s| (70..=100).contains(&s));
        inside |= now && on().is_some_and(|a| a == active);
        match state(active.as_str(), ACTIVE) {
            Some(2) => return Ok(()),
            Some(0 | 1) if Instant::now() < until => (),
            // (Gone, or going: it did not work.)
            _ => break,
        }
    }
    let ended = ENDED.lock().unwrap().iter().find(|e| e.0 == active.as_str()).map(|e| e.1);
    if let Some(on) = ended {
        // (One that never was on may have a wrong password.)
        if let Some((new, _)) = fresh.filter(|_| !on) {
            let _ = s.call(new.as_str(), SETTINGS, "Delete", &());
        }
        return Ok(());
    }
    // (A stick that was pulled out.)
    let pulled = device.as_str() != "/" && state(device.as_str(), DEVICE).is_none();
    if inside && !pulled {
        return Err((t!("it lets you in, but gives no address").into(), false));
    }
    // One that never worked is not kept.
    if let Some((new, _)) = fresh {
        let _ = s.call(new.as_str(), SETTINGS, "Delete", &());
    }
    if pulled {
        return Err((t!("its device is gone").into(), false));
    }
    if net.kind == Kind::Vpn {
        // (Which passwords a tunnel wants, only its own program knows.)
        let ask = format!("nmcli --ask connection up \"{}\"", net.name);
        return Err((t!("it did not connect; if its password is not saved: {}", ask), false));
    }
    if matches!(net.kind, Kind::Wifi { lock: Lock::Account, .. }) {
        let why = t!("it did not connect: are the name, the password and its server right?");
        return Err((why.into(), true));
    }
    let locked = matches!(net.kind, Kind::Wifi { lock: Lock::Password | Lock::Sae, .. });
    let why = if locked { t!("it did not connect: is the password right?") } else { t!("it did not connect") };
    Err((why.into(), locked))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(kind: Kind, name: &str, is: Is) -> Net {
        Net { kind, name: name.into(), is, saved: None, device: None, point: None, active: None, hidden: false }
    }

    #[test]
    fn only_what_is_worth_knowing_is_in_the_bar() {
        let wifi = |n| Kind::Wifi { strength: n, lock: Lock::Open };
        let s = |is, nets| State { wifi: None, is, nets }.short();
        assert_eq!(s(Is::On, vec![net(Kind::Wired, "Cable", Is::On)]), "");
        assert_eq!(s(Is::On, vec![net(wifi(9), "Home", Is::On), net(Kind::Vpn, "Work", Is::On)]), "Home  Work");
        assert_eq!(s(Is::Connecting, vec![net(wifi(9), "Home", Is::Connecting)]), "connecting");
        assert_eq!(s(Is::Off, vec![]), "offline");
        let mut all = vec![
            net(Kind::Vpn, "v", Is::Off),
            net(wifi(30), "weak", Is::Off),
            net(wifi(90), "strong", Is::Off),
            net(wifi(5), "mine", Is::On),
            net(Kind::Wired, "c", Is::Off),
        ];
        sort(&mut all);
        assert_eq!(all.iter().map(|n| &n.name[..]).collect::<Vec<_>>(), ["c", "mine", "strong", "weak", "v"]);
    }

    #[test]
    fn a_new_password_leaves_the_rest() {
        let v = |s: &str| OwnedValue::from(zbus::zvariant::Str::from(s.to_string()));
        let ip = HashMap::from([("method".to_string(), v("manual"))]);
        let old = HashMap::from([("key-mgmt".into(), v("sae")), ("psk-flags".into(), OwnedValue::from(1u32))]);
        let mut all: HashMap<String, Props> = HashMap::from([("ipv4".into(), ip.clone()), (SECURITY.into(), old)]);
        with_password(&mut all, "wpa-psk", "secret");
        assert_eq!(all["ipv4"], ip);
        assert_eq!(all[SECURITY], HashMap::from([("key-mgmt".into(), v("wpa-psk")), ("psk".into(), v("secret"))]));
    }

    #[test]
    fn a_login_checks_whose_server_it_is() {
        let mut l = Login::default();
        assert!(l.lacks().unwrap().contains("user name"));
        l.user = "ann".into();
        assert!(l.lacks().unwrap().contains("password"));
        "secret".chars().for_each(|c| l.password.push(c));
        assert!(l.lacks().unwrap().contains("server"));
        l.user = "ann@uni.example".into();
        assert_eq!((l.lacks(), l.server()), (None, "uni.example"));
        let text = |p: &Props, n: &str| get::<String>(p, n);
        let p = l.copy().settings();
        assert_eq!(text(&p, "domain-suffix-match").unwrap(), "uni.example");
        assert_eq!(
            (get::<bool>(&p, "system-ca-certs"), text(&p, "phase2-auth").unwrap()),
            (Some(true), "mschapv2".into())
        );
        assert_eq!(get::<Vec<String>>(&p, "eap").unwrap(), ["peap"]);
        (l.server, l.way) = (Some("radius.uni.example".into()), Way::TtlsPap);
        l.check = Check::File("/nowhere/ca.pem".into());
        assert!(l.lacks().unwrap().contains("/nowhere/ca.pem"));
        let p = l.settings();
        assert_eq!(get::<Vec<u8>>(&p, "ca-cert").unwrap(), b"file:///nowhere/ca.pem\0");
        assert_eq!(text(&p, "domain-suffix-match").unwrap(), "radius.uni.example");
        assert!(!p.contains_key("system-ca-certs"));
        // For one that is known: what it had before is gone, and the rest stays.
        let ip = Props::from([("method".into(), own("manual"))]);
        let old = Props::from([("ca-cert".into(), own("x"))]);
        let mut all = HashMap::from([("ipv4".to_string(), ip.clone()), ("802-1x".into(), old)]);
        l.check = Check::Nothing;
        with(&mut all, &net(Kind::Wifi { strength: 1, lock: Lock::Account }, "x", Is::Off), &Typed::Login(&l));
        assert_eq!((&all["ipv4"], text(&all[SECURITY], "key-mgmt").unwrap()), (&ip, "wpa-eap".into()));
        assert!(!all["802-1x"].contains_key("ca-cert") && !all["802-1x"].contains_key("domain-suffix-match"));
    }

    #[test]
    fn a_stream_of_news_is_not_waited_out() {
        let (to, work) = mpsc::channel();
        let sends = std::thread::spawn(move || {
            while to.send(()).is_ok() {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let (began, until) = (Instant::now(), together());
        let mut n = 0;
        while soon(&work, until).is_some() {
            n += 1;
        }
        assert!(n > 1 && began.elapsed() < Duration::from_secs(1), "{n} in {:?}", began.elapsed());
        drop(work);
        sends.join().unwrap();
    }

    #[test]
    fn how_a_network_is_locked() {
        let p = |flags: u32, wpa: u32, rsn: u32| {
            let v = |n: u32| OwnedValue::from(n);
            lock(&HashMap::from([("Flags".into(), v(flags)), ("WpaFlags".into(), v(wpa)), ("RsnFlags".into(), v(rsn))]))
        };
        assert_eq!((p(0, 0, 0), p(1, 0, 0x188), p(1, 0x10a, 0x188)), (Lock::Open, Lock::Password, Lock::Password));
        assert_eq!((p(1, 0, 0x488), p(1, 0, 0x588)), (Lock::Sae, Lock::Password), "both: the older way works too");
        assert_eq!((p(1, 0, 0x288), p(0, 0, 0x888)), (Lock::Account, Lock::Open));
    }
}

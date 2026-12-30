//! Bluetooth, as BlueZ has it: which devices there are, connecting to them, and what a new one asks. A thread of its own.

use std::sync::mpsc;
use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::blocking::Connection;
use zbus::message::Type;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, Value};
use zbus::Message;

use crate::network::{soon, together, Is};
use crate::objects::{get, plain, Objects, Service};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const AGENT: &str = "org.bluez.Agent1";
const OURS: &str = "/org/undrscores/oblong/bluetooth";

#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    path: String,
    pub name: String,
    pub is: Is,
    /// It was paired before; others were found just now.
    pub known: bool,
    pub battery: Option<u8>,
    /// How well it is heard.
    near: i16,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct State {
    pub on: bool,
    pub devices: Vec<Device>,
}

impl Device {
    pub fn path(&self) -> &str {
        &self.path
    }
}

impl State {
    /// For the bar: only a battery that is nearly empty.
    pub fn short(&self) -> String {
        let low = self.devices.iter().filter(|d| d.is == Is::On && d.battery.is_some_and(|b| b <= 15));
        low.map(|d| format!("{} {}%", d.name, d.battery.unwrap_or(0))).collect::<Vec<_>>().join("  ")
    }
}

/// What a new device wants to know, or to be told.
#[derive(Clone, PartialEq, Debug)]
pub enum Wants {
    /// Is this what it shows?
    Same(String),
    /// May it?
    Allow,
    /// To be typed here: digits only, or anything.
    Code { digits: bool },
}

pub struct Asked {
    pub device: String,
    pub wants: Wants,
    bus: Connection,
    call: Message,
}

impl Asked {
    /// `code`: what was typed, for those that want one.
    pub fn yes(&self, code: &str) {
        let head = self.call.header();
        let _ = match self.wants {
            Wants::Code { digits: true } => self.bus.reply(&head, &code.trim().parse::<u32>().unwrap_or(0)),
            Wants::Code { .. } => self.bus.reply(&head, &code),
            _ => self.bus.reply(&head, &()),
        };
    }

    pub fn no(&self) {
        let _ = self.bus.reply_error(&self.call.header(), "org.bluez.Error.Rejected", &"no");
    }
}

pub enum Do {
    Look(bool),
    Power(bool),
    Connect(Box<Device>),
    Disconnect(Box<Device>),
    Forget(Box<Device>),
}

pub enum Event {
    /// None: there is no Bluetooth.
    State(Option<State>),
    Asked(Box<Asked>),
    /// To be typed on the device.
    Show(String),
    /// It no longer asks.
    Never,
    /// How connecting went: nothing to say, or what is wrong.
    Done(Option<String>),
}

enum Job {
    Changed,
    Do(Do),
}

pub struct Bluetooth(mpsc::Sender<Job>);

impl Bluetooth {
    pub fn ask(&self, d: Do) {
        let _ = self.0.send(Job::Do(d));
    }
}

pub fn start(to: Sender<Event>) -> Bluetooth {
    let (jobs, work) = mpsc::channel();
    let signals = jobs.clone();
    std::thread::spawn(move || {
        let (calls, asked) = mpsc::channel();
        let news = move |m: Message| {
            if m.message_type() == Type::MethodCall {
                let _ = calls.send(m);
                return None;
            }
            Some(Job::Changed)
        };
        if let Ok(s) = Service::connect(BLUEZ, "/", signals, news) {
            let (bus, events) = (s.bus.clone(), to.clone());
            std::thread::spawn(move || asked.iter().for_each(|m| called(&bus, &m, &events)));
            serve(&s, &work, &to);
        }
    });
    Bluetooth(jobs)
}

fn adapter(o: &Objects) -> Option<String> {
    o.with(ADAPTER).next().map(|a| a.0.to_string())
}

fn serve(s: &Service, work: &mpsc::Receiver<Job>, to: &Sender<Event>) {
    let (mut looking, mut searching, mut said) = (false, false, None);
    // The BlueZ that knows us.
    let mut knows: Option<String> = None;
    let mut next = Some(Job::Changed);
    loop {
        let until = together();
        while let Some(job) = next {
            match job {
                Job::Changed => (),
                Job::Do(Do::Look(on)) => looking = on,
                Job::Do(d) => {
                    let (s, to) = (s.clone(), to.clone());
                    std::thread::spawn(move || act(&s, d, &to));
                }
            }
            next = soon(work, until);
        }
        let runs = s.runs();
        if knows.is_some() && knows != runs {
            // It ended, or is another one now: nobody waits for an answer, and it does not search.
            (knows, searching) = (None, false);
            let _ = to.send(Event::Never);
        }
        let objects = runs.as_ref().and_then(|_| s.objects().ok());
        if runs.is_some() && knows.is_none() {
            // Who is asked when a device pairs.
            let ours = ObjectPath::try_from(OURS).expect("a path");
            let manager = |method, body: &_| s.call("/org/bluez", "org.bluez.AgentManager1", method, body);
            knows = runs.filter(|_| manager("RegisterAgent", &(&ours, "KeyboardDisplay")).is_ok());
            let _ = s.call("/org/bluez", "org.bluez.AgentManager1", "RequestDefaultAgent", &(&ours,));
        }
        let state = objects.as_ref().and_then(read);
        // It looks for new ones while somebody looks at them.
        let search = looking && state.as_ref().is_some_and(|s| s.on);
        if let Some(a) = objects.as_ref().and_then(adapter).filter(|_| search != searching) {
            let _ = s.call(&a, ADAPTER, if search { "StartDiscovery" } else { "StopDiscovery" }, &());
            searching = search;
        }
        searching &= state.as_ref().is_some_and(|s| s.on);
        if said.as_ref() != Some(&state) {
            if to.send(Event::State(state.clone())).is_err() {
                return;
            }
            said = Some(state);
        }
        next = match work.recv() {
            Ok(j) => Some(j),
            Err(_) => return,
        };
    }
}

fn read(o: &Objects) -> Option<State> {
    let on = o.with(ADAPTER).any(|(_, a)| get::<bool>(a, "Powered") == Some(true));
    adapter(o)?;
    let mut devices: Vec<Device> = o
        .with(DEVICE)
        .filter_map(|(path, d)| {
            let is = |name| get::<bool>(d, name) == Some(true);
            let known = is("Paired") || is("Bonded") || is("Trusted");
            // (One without a name says nothing to anybody. `Alias` is its address then.)
            let name = if known { get::<String>(d, "Alias")? } else { get::<String>(d, "Name")? };
            let battery = o.get(path, "org.bluez.Battery1").and_then(|b| get::<u8>(b, "Percentage"));
            let near = get::<i16>(d, "RSSI").unwrap_or(-127);
            // (Heard long ago: only what is there now is found.)
            (known || is("Connected") || near > -127).then(|| Device {
                path: path.into(),
                name,
                is: if is("Connected") { Is::On } else { Is::Off },
                known,
                battery,
                near,
            })
        })
        .collect();
    devices.sort_by_key(|d| (d.is == Is::Off, !d.known, if d.known { 0 } else { -d.near / 15 }, d.name.to_lowercase()));
    // (How near it is only says where it is in the list.)
    devices.iter_mut().for_each(|d| d.near = 0);
    Some(State { on, devices })
}

fn act(s: &Service, d: Do, to: &Sender<Event>) {
    let result = match d {
        Do::Look(_) => return,
        Do::Power(on) => {
            let adapter = s.objects().ok().as_ref().and_then(adapter);
            adapter.map_or(Ok(()), |a| s.set(&a, ADAPTER, "Powered", Value::from(on)))
        }
        Do::Connect(d) => connect(s, &d),
        Do::Disconnect(d) => s.call(&d.path, DEVICE, "Disconnect", &()).map(drop),
        Do::Forget(d) => {
            let of = d.path.rsplit_once('/').map_or("/org/bluez/hci0", |p| p.0);
            let device = ObjectPath::try_from(d.path.as_str()).map_err(zbus::Error::from);
            device.and_then(|p| s.call(of, ADAPTER, "RemoveDevice", &(p,)).map(drop))
        }
    };
    let _ = to.send(Event::Done(result.err().map(|e| plain(&e))));
}

fn connect(s: &Service, d: &Device) -> zbus::Result<()> {
    if !d.known {
        match s.call(&d.path, DEVICE, "Pair", &()) {
            // (It did that by itself while the list was open.)
            Err(zbus::Error::MethodError(name, ..)) if name == "org.bluez.Error.AlreadyExists" => (),
            paired => drop(paired?),
        }
        // Then it may connect by itself from now on: a trackpad, a headset.
        s.set(&d.path, DEVICE, "Trusted", Value::from(true))?;
    }
    let connect = || s.call(&d.path, DEVICE, "Connect", &()).map(drop);
    match connect() {
        // (Some need a moment after pairing.)
        Err(zbus::Error::MethodError(..)) if !d.known => {
            std::thread::sleep(Duration::from_secs(1));
            connect()
        }
        done => done,
    }
}

/// BlueZ asks what a device wants.
fn called(bus: &Connection, m: &Message, to: &Sender<Event>) {
    let head = m.header();
    let member = head.member().map(ToString::to_string).unwrap_or_default();
    let from = head.sender().map(ToString::to_string).unwrap_or_default();
    // (Only BlueZ: anybody else could have somebody type a code for them.)
    let owner = bus.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "GetNameOwner",
        &(BLUEZ,),
    );
    let known = owner.is_ok_and(|o| o.body().deserialize::<String>().is_ok_and(|o| o == from));
    if !known || head.interface().is_none_or(|i| i != AGENT) {
        let _ = bus.reply_error(&head, "org.freedesktop.DBus.Error.UnknownMethod", &"there is no such method");
        return;
    }
    let body = m.body();
    let name = |path: &OwnedObjectPath| {
        let of = (DEVICE, "Alias");
        let p = Some("org.freedesktop.DBus.Properties");
        let a = bus.call_method(Some(BLUEZ), path, p, "Get", &of).ok()?;
        String::try_from(a.body().deserialize::<zbus::zvariant::OwnedValue>().ok()?).ok()
    };
    let ask = |path: &OwnedObjectPath, wants| {
        let device = name(path).unwrap_or(t!("a device").into());
        let _ = to.send(Event::Asked(Box::new(Asked { device, wants, bus: bus.clone(), call: m.clone() })));
    };
    let done = || drop(bus.reply(&head, &()));
    match member.as_str() {
        "RequestConfirmation" => {
            if let Ok((d, key)) = body.deserialize::<(OwnedObjectPath, u32)>() {
                ask(&d, Wants::Same(format!("{key:06}")));
            }
        }
        "RequestAuthorization" => {
            if let Ok(d) = body.deserialize::<OwnedObjectPath>() {
                ask(&d, Wants::Allow);
            }
        }
        "RequestPinCode" | "RequestPasskey" => {
            if let Ok(d) = body.deserialize::<OwnedObjectPath>() {
                ask(&d, Wants::Code { digits: member == "RequestPasskey" });
            }
        }
        // (It is paired already: what it is for is decided.)
        "AuthorizeService" => done(),
        "DisplayPinCode" => {
            if let Ok((d, code)) = body.deserialize::<(OwnedObjectPath, String)>() {
                show(to, name(&d), &code);
            }
            done();
        }
        "DisplayPasskey" => {
            if let Ok((d, key, _)) = body.deserialize::<(OwnedObjectPath, u32, u16)>() {
                show(to, name(&d), &format!("{key:06}"));
            }
            done();
        }
        "Cancel" | "Release" => {
            let _ = to.send(Event::Never);
            done();
        }
        _ => drop(bus.reply_error(&head, "org.freedesktop.DBus.Error.UnknownMethod", &"there is no such method")),
    }
}

fn show(to: &Sender<Event>, name: Option<String>, code: &str) {
    let on = name.unwrap_or(t!("the device").into());
    let _ = to.send(Event::Show(t!("type {} on {}, and Enter", code, on)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_battery_that_is_nearly_empty_is_in_the_bar() {
        let d =
            |name: &str, is, battery| Device { path: "/".into(), name: name.into(), is, known: true, battery, near: 0 };
        let devices = vec![d("Pad", Is::On, Some(9)), d("Buds", Is::On, Some(80)), d("Old", Is::Off, Some(1))];
        assert_eq!(State { on: true, devices }.short(), "Pad 9%");
    }
}

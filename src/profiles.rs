//! Power profiles: fast, or quiet and saving. power-profiles-daemon has them, or tuned in its place; without them there
//! is nothing to choose.

use std::sync::mpsc;

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::blocking::{Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::Value;

use crate::objects::{get, Props};

const NAME: &str = "net.hadess.PowerProfiles";
const PATH: &str = "/net/hadess/PowerProfiles";
const DBUS: &str = "org.freedesktop.DBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, PartialEq, Debug)]
pub struct Profiles {
    pub now: String,
    pub all: Vec<String>,
}

impl Profiles {
    /// The one after it, or before it, around the ends.
    pub fn next(&self, by: isize) -> Option<&String> {
        let at = self.all.iter().position(|p| *p == self.now).unwrap_or(0);
        self.all.get((at as isize + by).rem_euclid(self.all.len().max(1) as isize) as usize)
    }
}

enum Job {
    Look,
    Set(String),
    Hold(bool),
}

pub struct Service(mpsc::Sender<Job>);

impl Service {
    pub fn set(&self, to: &str) {
        let _ = self.0.send(Job::Set(to.into()));
    }

    /// The fast one for as long as this lasts. The service goes back by itself, also when oblong is gone, and not when
    /// somebody has chosen another one meanwhile.
    pub fn hold(&self, on: bool) {
        let _ = self.0.send(Job::Hold(on));
    }
}

/// `to` hears what is so now, whenever that changes. None: there is no such service.
pub fn start(to: Sender<Option<Profiles>>) -> Service {
    let (jobs, work) = mpsc::channel::<Job>();
    let signals = jobs.clone();
    std::thread::spawn(move || {
        // (Without a bus there is nothing to say about it: many computers have no such service either.)
        let Ok(bus) = connect(signals) else { return };
        let (mut was, mut held) = (None, None::<u32>);
        for job in work {
            match job {
                Job::Look => (),
                Job::Set(name) => {
                    let body = (NAME, "ActiveProfile", Value::from(name));
                    let _ = bus.call_method(Some(NAME), PATH, Some(PROPERTIES), "Set", &body);
                }
                // (Not every computer has a fast one.)
                Job::Hold(true) if held.is_none() => {
                    let body = ("performance", "game mode", "oblong");
                    let cookie = bus.call_method(Some(NAME), PATH, Some(NAME), "HoldProfile", &body);
                    held = cookie.ok().and_then(|c| c.body().deserialize().ok());
                }
                Job::Hold(true) => (),
                Job::Hold(false) => {
                    if let Some(cookie) = held.take() {
                        let _ = bus.call_method(Some(NAME), PATH, Some(NAME), "ReleaseProfile", &(cookie,));
                    }
                }
            }
            let now = read(&bus);
            if now != was {
                was.clone_from(&now);
                if to.send(now).is_err() {
                    return;
                }
            }
        }
    });
    Service(jobs)
}

fn connect(jobs: mpsc::Sender<Job>) -> zbus::Result<Connection> {
    let bus = Connection::system()?;
    let messages = MessageIterator::from(&bus);
    let rules = [
        format!("type='signal',path='{PATH}',member='PropertiesChanged'"),
        format!("type='signal',sender='{DBUS}',member='NameOwnerChanged',arg0='{NAME}'"),
    ];
    for rule in rules {
        bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "AddMatch", &(rule,))?;
    }
    let _ = jobs.send(Job::Look);
    std::thread::spawn(move || {
        for _ in messages.flatten().filter(|m| m.message_type() == Type::Signal) {
            if jobs.send(Job::Look).is_err() {
                return;
            }
        }
    });
    Ok(bus)
}

/// (This starts it when it is there but does not run: it is made for that.)
fn read(bus: &Connection) -> Option<Profiles> {
    let answer = bus.call_method(Some(NAME), PATH, Some(PROPERTIES), "GetAll", &(NAME,)).ok()?;
    let p = answer.body().deserialize::<Props>().ok()?;
    let all = get::<Vec<Props>>(&p, "Profiles")?;
    let all: Vec<_> = all.iter().filter_map(|p| get::<String>(p, "Profile")).collect();
    Some(Profiles { now: get(&p, "ActiveProfile")?, all }).filter(|p| p.all.len() > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn around() {
        let p = Profiles { now: "b".into(), all: ["a", "b", "c"].map(String::from).to_vec() };
        assert_eq!((p.next(1).unwrap().as_str(), p.next(-1).unwrap().as_str()), ("c", "a"));
        let last = Profiles { now: "c".into(), ..p };
        assert_eq!(last.next(1).unwrap(), "a");
    }
}

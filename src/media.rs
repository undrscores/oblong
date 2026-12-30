//! What plays: music and video players, and browsers, say it on the session's D-Bus and take orders there (MPRIS). A
//! thread of its own: a program may be slow to answer.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::blocking::{connection::Builder, Connection, MessageIterator};
use zbus::message::Type;
use zbus::zvariant::OwnedValue;

use crate::objects::{get, Props};

const NAMES: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PATH: &str = "/org/mpris/MediaPlayer2";
const DBUS: &str = "org.freedesktop.DBus";

#[derive(Clone, PartialEq, Debug)]
pub struct Player {
    /// On the bus.
    name: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

impl Player {
    /// Who and what, in one line.
    pub fn about(&self) -> String {
        match (&self.artist[..], &self.title[..]) {
            ("", title) => title.into(),
            (artist, title) => format!("{artist} - {title}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Toggle,
    Play,
    Pause,
    Next,
    Previous,
}

enum Job {
    /// Something is different.
    Look,
    Do(Do),
}

pub struct Media(mpsc::Sender<Job>);

impl Media {
    pub fn ask(&self, d: Do) {
        let _ = self.0.send(Job::Do(d));
    }
}

/// `to` gets the players that there are whenever that changes: first the one that orders are for.
pub fn start(to: Sender<Vec<Player>>) -> Media {
    let (jobs, work) = mpsc::channel();
    let signals = jobs.clone();
    std::thread::spawn(move || match connect(signals) {
        Ok(bus) => serve(&bus, &work, &to),
        Err(e) => eprintln!("oblong: it does not hear what plays: {e}"),
    });
    Media(jobs)
}

fn connect(jobs: mpsc::Sender<Job>) -> zbus::Result<Connection> {
    let bus = Builder::session()?.method_timeout(Duration::from_secs(2)).build()?;
    let messages = MessageIterator::from(&bus);
    let rules = [
        format!("type='signal',path='{PATH}',member='PropertiesChanged'"),
        format!("type='signal',sender='{DBUS}',member='NameOwnerChanged',arg0namespace='{NAMES}'"),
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

fn serve(bus: &Connection, work: &mpsc::Receiver<Job>, to: &Sender<Vec<Player>>) {
    let mut players: Vec<Player> = Vec::new();
    while let Ok(job) = work.recv() {
        // (One song can say many things at once.)
        let mut orders: Vec<Do> = Vec::new();
        for j in std::iter::once(job).chain(work.try_iter()) {
            if let Job::Do(d) = j {
                orders.push(d);
            }
        }
        for d in &orders {
            let Some(p) = players.first() else { break };
            let method = match d {
                Do::Toggle => "PlayPause",
                Do::Play => "Play",
                Do::Pause => "Pause",
                Do::Next => "Next",
                Do::Previous => "Previous",
            };
            let _ = bus.call_method(Some(&*p.name), PATH, Some(PLAYER), method, &());
        }
        let new = order(&players, read(bus));
        if new != players {
            players = new;
            if to.send(players.clone()).is_err() {
                return;
            }
        }
    }
}

/// What plays comes first, and of those what began last; then the one that did before.
fn order(was: &[Player], mut now: Vec<Player>) -> Vec<Player> {
    let place = |p: &Player| was.iter().position(|w| w.name == p.name);
    let began = |p: &Player| p.playing && place(p).is_none_or(|i| !was[i].playing);
    now.sort_by_key(|p| (!p.playing, !began(p), place(p).unwrap_or(usize::MAX)));
    now
}

fn read(bus: &Connection) -> Vec<Player> {
    let Ok(answer) = bus.call_method(Some(DBUS), "/org/freedesktop/DBus", Some(DBUS), "ListNames", &()) else {
        return Vec::new();
    };
    let names = answer.body().deserialize::<Vec<String>>().unwrap_or_default();
    // (playerctld says the same as others do.)
    let is = |n: &str| n.strip_prefix(NAMES).is_some_and(|n| n.starts_with('.') && n != ".playerctld");
    names.into_iter().filter(|n| is(n)).filter_map(|n| player(bus, n)).collect()
}

fn player(bus: &Connection, name: String) -> Option<Player> {
    let all = |interface: &str| {
        let properties = Some("org.freedesktop.DBus.Properties");
        let answer = bus.call_method(Some(&*name), PATH, properties, "GetAll", &(interface,)).ok()?;
        answer.body().deserialize::<Props>().ok()
    };
    let p = all(PLAYER)?;
    let status = get::<String>(&p, "PlaybackStatus").unwrap_or_default();
    let about = get::<HashMap<String, OwnedValue>>(&p, "Metadata").unwrap_or_default();
    let one = |s: String| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut title = get::<String>(&about, "xesam:title").map(one).unwrap_or_default();
    // (Nothing is in it.)
    if title.is_empty() && status != "Playing" {
        return None;
    }
    if title.is_empty() {
        title = all(NAMES).and_then(|p| get::<String>(&p, "Identity")).unwrap_or("something".into());
    }
    let artist = get::<Vec<String>>(&about, "xesam:artist").map(|a| one(a.join(", "))).unwrap_or_default();
    Some(Player { name, title, artist, playing: status == "Playing" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_are_for_what_plays() {
        let p = |name: &str, playing| Player { name: name.into(), title: name.into(), artist: String::new(), playing };
        let names = |all: &[Player]| all.iter().map(|p| p.name.clone()).collect::<String>();
        let first = order(&[], vec![p("a", false), p("b", true)]);
        assert_eq!(names(&first), "ba");
        let both = order(&first, vec![p("a", true), p("b", true)]);
        assert_eq!(names(&both), "ab", "what began last");
        let still = order(&both, vec![p("b", true), p("a", true)]);
        assert_eq!(names(&still), "ab");
        let none = order(&still, vec![p("b", false), p("a", false)]);
        assert_eq!(names(&none), "ab", "to go on with");
        let about = Player { artist: "Who".into(), ..p("What", true) }.about();
        assert_eq!((about, p("x", true).about()), ("Who - What".into(), "x".into()));
    }
}

//! logind: what the computer does with this session. The screen has to be locked before the computer sleeps, which waits
//! a few seconds for that, and when `loginctl lock-session` asks. A thread, because it waits for the bus.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{OwnedFd, OwnedObjectPath};
use zbus::MatchRule;

const LOGIND: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

/// `before_sleep`: whether it locks then. `failed` hears why something did not work.
pub fn start(file: Option<PathBuf>, before_sleep: Arc<AtomicBool>, failed: Sender<String>) {
    std::thread::spawn(move || {
        // (Without logind there is nothing to wait for.)
        if let Err(e) = watch(file.as_deref(), &before_sleep, &failed) {
            eprintln!("oblong: no logind, so nothing locks the screen before the computer sleeps: {e}");
        }
    });
}

fn watch(file: Option<&std::path::Path>, before_sleep: &AtomicBool, failed: &Sender<String>) -> zbus::Result<()> {
    let bus = Connection::system()?;
    // As long as this is open, the computer waits before it sleeps.
    let wait = || {
        let words = ("sleep", "oblong", "lock the screen", "delay");
        bus.call_method(Some(LOGIND), PATH, Some(MANAGER), "Inhibit", &words)?.body().deserialize::<OwnedFd>()
    };
    let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(LOGIND)?.build();
    let signals = MessageIterator::for_match_rule(rule, &bus, None)?;
    let mut waits = Some(wait()?);
    for signal in signals {
        let signal = signal?;
        let head = signal.header();
        let lock = || {
            if let Err(e) = crate::lock::start(file) {
                let _ = failed.send(e);
            }
        };
        let of = |interface: &str, member: &str| {
            head.interface().is_some_and(|i| i == interface) && head.member().is_some_and(|m| m == member)
        };
        if of(MANAGER, "PrepareForSleep") {
            if signal.body().deserialize::<bool>()? {
                if before_sleep.load(Ordering::Relaxed) {
                    lock();
                }
                waits = None;
            } else if waits.is_none() {
                waits = Some(wait()?);
            }
        } else if of(SESSION, "Lock") && head.path().map(zbus::zvariant::ObjectPath::as_str) == ours(&bus).as_deref() {
            lock();
        }
    }
    Ok(())
}

/// The session that this user sits at. (oblong runs as a service, which is in none.)
fn ours(bus: &Connection) -> Option<String> {
    let of = ("org.freedesktop.login1.User", "Display");
    let get = bus.call_method(
        Some(LOGIND),
        "/org/freedesktop/login1/user/self",
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &of,
    );
    let value = get.ok()?.body().deserialize::<zbus::zvariant::OwnedValue>().ok()?;
    let (_, path) = <(String, OwnedObjectPath)>::try_from(value).ok()?;
    Some(path.to_string())
}

/// Let the computer sleep.
pub fn sleep(failed: Sender<String>) {
    std::thread::spawn(move || {
        let call = || Connection::system()?.call_method(Some(LOGIND), PATH, Some(MANAGER), "Suspend", &(false,));
        if let Err(e) = call() {
            let _ = failed.send(format!("the computer does not sleep: {e}"));
        }
    });
}

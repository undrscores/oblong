//! The notification service that programs talk to, on the session's D-Bus.
//! (https://specifications.freedesktop.org/notification-spec)

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::blocking::Connection;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::zvariant::OwnedValue;

use crate::notes::Note;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

pub enum Said {
    /// To answer over.
    Ready(Connection),
    Note(Box<Note>),
    /// The program takes one back.
    Close(u32),
    Failed(String),
}

/// Why one is gone, in the numbers of the specification.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Why {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
}

struct Service {
    to: Sender<Said>,
    last: AtomicU32,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Service {
    // (The bus gives the map itself.)
    #[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        _app_icon: String,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<&str, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let next = || self.last.fetch_add(1, Ordering::Relaxed).wrapping_add(1).max(1);
        let id = if replaces_id > 0 { replaces_id } else { next() };
        let _ =
            self.to.send(Said::Note(Box::new(Note::new(id, app_name, summary, body, actions, &hints, expire_timeout))));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.to.send(Said::Close(id));
    }

    fn get_capabilities(&self) -> Vec<&str> {
        // (No "body-markup": text is only text here.)
        vec!["actions", "body", "persistence", "x-canonical-private-synchronous"]
    }

    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("oblong", "undrscores", env!("CARGO_PKG_VERSION"), "1.2")
    }
}

/// In a thread, because the bus may be slow to answer.
pub fn start(to: Sender<Said>) {
    std::thread::spawn(move || {
        let connect = || {
            let bus = Connection::session()?;
            bus.object_server().at(PATH, Service { to: to.clone(), last: AtomicU32::new(0) })?;
            // Another program that does this keeps it. When it ends, it is oblong's turn.
            let got = bus.request_name_with_flags(NAME, RequestNameFlags::AllowReplacement.into())?;
            zbus::Result::Ok((bus, got))
        };
        let _ = match connect() {
            Ok((bus, got)) => {
                if got == RequestNameReply::InQueue {
                    let _ = to.send(Said::Failed("another program shows them already".into()));
                }
                to.send(Said::Ready(bus))
            }
            Err(e) => to.send(Said::Failed(e.to_string())),
        };
    });
}

/// (Nobody may be listening any more.)
fn emit<B: serde::Serialize + zbus::zvariant::DynamicType>(bus: &Connection, name: &str, body: &B) {
    let _ = bus.emit_signal(None::<&str>, PATH, NAME, name, body);
}

pub fn closed(bus: &Connection, id: u32, why: Why) {
    emit(bus, "NotificationClosed", &(id, why as u32));
}

/// `token` lets the program take the focus.
pub fn invoked(bus: &Connection, id: u32, action: &str, token: Option<&str>) {
    if let Some(t) = token {
        emit(bus, "ActivationToken", &(id, t));
    }
    emit(bus, "ActionInvoked", &(id, action));
}

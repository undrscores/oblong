//! What happens when nobody uses the computer: the screen is dimmed as a warning, locked, and turned off, and the
//! computer may sleep. uwc keeps the time (ext-idle-notify), and waits while a film asks for that.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use smithay_client_toolkit::reexports::client::{delegate_noop, Connection, Dispatch};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{Event, ExtIdleNotificationV1};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    Dim,
    Lock,
    ScreenOff,
    Sleep,
}

#[derive(Default)]
pub struct Idle {
    pub notifier: Option<ExtIdleNotifierV1>,
    timers: Vec<ExtIdleNotificationV1>,
    /// What the timers are for, and after how long.
    set: Vec<(What, Duration)>,
    pub(super) dim: bool,
    off: bool,
    /// Something could not be done.
    pub failed: Option<Sender<String>>,
    pub before_sleep: Arc<AtomicBool>,
}

impl Shell {
    pub(super) fn turn_idle(&mut self) {
        let (c, idle) = (&self.config.idle, &mut self.idle);
        idle.before_sleep.store(c.before_sleep, Ordering::Relaxed);
        let mut wanted = Vec::new();
        if c.fullscreen || !in_use(&self.state) {
            let all =
                [(What::Dim, c.dim), (What::Lock, c.lock), (What::ScreenOff, c.screen_off), (What::Sleep, c.sleep)];
            wanted.extend(all.into_iter().filter_map(|(what, after)| Some((what, after?))));
        }
        if wanted == idle.set {
            return;
        }
        let (Some(notifier), Some(seat)) = (&idle.notifier, self.seats.seats().next()) else { return };
        idle.timers.drain(..).for_each(|t| t.destroy());
        let new = |(what, after): &(What, Duration)| {
            notifier.get_idle_notification(after.as_millis() as u32, &seat, &self.qh, *what)
        };
        idle.timers = wanted.iter().map(new).collect();
        idle.set = wanted;
        // (Nobody says any more that these are over.)
        idle.dim = false;
        if std::mem::take(&mut idle.off) {
            self.uwc.send("dpms on");
        }
    }

    fn idled(&mut self, what: What) {
        match what {
            What::Dim => self.idle.dim = true,
            What::Lock => self.lock(),
            What::ScreenOff => {
                self.idle.off = true;
                self.uwc.send("dpms off");
            }
            What::Sleep => {
                if let Some(to) = self.idle.failed.clone() {
                    crate::session::sleep(to);
                }
            }
        }
    }

    fn resumed(&mut self, what: What) {
        match what {
            What::Dim => self.idle.dim = false,
            What::ScreenOff if std::mem::take(&mut self.idle.off) => self.uwc.send("dpms on"),
            _ => (),
        }
    }

    /// (It takes a moment, and says so when it does not work: whoever walks away has to be able to trust it.)
    pub(super) fn lock(&mut self) {
        let (file, failed) = (self.file.clone(), self.idle.failed.clone());
        std::thread::spawn(move || {
            if let (Err(e), Some(to)) = (crate::lock::start(file.as_deref()), failed) {
                let _ = to.send(e);
            }
        });
    }
}

/// A game or a film fills a screen. Not all of them say so, and a gamepad is not seen by uwc.
fn in_use(s: &State) -> bool {
    s.windows.iter().any(|w| {
        w.fullscreen && !w.minimized && s.monitor(&w.monitor).is_some_and(|m| w.pinned || m.shown() & w.tags != 0)
    })
}

impl Dispatch<ExtIdleNotificationV1, What> for Shell {
    fn event(
        s: &mut Self,
        timer: &ExtIdleNotificationV1,
        e: Event,
        what: &What,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // (One that was replaced may still have something to say.)
        if !s.idle.timers.contains(timer) {
            return;
        }
        match e {
            Event::Idled => s.idled(*what),
            Event::Resumed => s.resumed(*what),
            _ => (),
        }
    }
}

delegate_noop!(Shell: ExtIdleNotifierV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_is_use() {
        let with = |window: &str| {
            let s = format!(
                r#"{{"monitors": [{{"name": "A", "tags": [{{"n": 1, "active": true}}, {{"n": 2, "active": false}}]}}],
                "windows": [{{"id": 1, "monitor": "A", {window}}}]}}"#
            );
            in_use(&serde_json::from_str(&s).unwrap())
        };
        assert!(with(r#""tags": 1, "fullscreen": true"#));
        assert!(!with(r#""tags": 1, "fullscreen": false"#));
        assert!(!with(r#""tags": 2, "fullscreen": true"#), "on a tag that does not show");
        assert!(!with(r#""tags": 1, "fullscreen": true, "minimized": true"#));
    }
}

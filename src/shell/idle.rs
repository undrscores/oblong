//! What happens when nobody uses the computer: the screen is dimmed as a warning, locked, and turned off. The
//! computer stays on: it is on or off, and which is up to you. uwc keeps the time (ext-idle-notify), and waits while a film asks for that.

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
        // (The dimming and the lock screen would be in the film.)
        let films = self.recording();
        let (c, idle) = (&self.config.idle, &mut self.idle);
        idle.before_sleep.store(c.before_sleep, Ordering::Relaxed);
        let mut wanted = Vec::new();
        // (Game mode by hand is for what uwc does not see: a gamepad.)
        let game = self.game.by_hand == Some(true);
        if !self.timers.awake() && !game && !films && !in_use(&self.state, c) {
            let all = [(What::Dim, c.dim), (What::Lock, c.lock), (What::ScreenOff, c.screen_off)];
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

/// A game or a film fills a screen. Not all of them say so, and a gamepad is not seen by uwc. Or a program that the
/// config names is to be seen.
fn in_use(s: &State, c: &crate::config::Idle) -> bool {
    s.windows.iter().filter(|w| !w.hidden()).any(|w| {
        let named = || c.awake.iter().any(|a| fits(a, &w.app_id));
        let Some(m) = s.monitor(&w.monitor).filter(|_| w.fullscreen && !c.fullscreen || named()) else { return false };
        // (Fullscreen it is on the screen, wherever the view is.)
        w.pinned || m.shown() & w.tags != 0 && (w.fullscreen || map::shows(m, w))
    })
}

/// A `*` stands for anything.
pub(super) fn fits(wanted: &str, name: &str) -> bool {
    let (wanted, name) = (wanted.to_lowercase(), name.to_lowercase());
    let mut parts = wanted.split('*');
    let Some(mut rest) = parts.next().and_then(|first| name.strip_prefix(first)) else { return false };
    let mut parts: Vec<_> = parts.collect();
    let Some(last) = parts.pop() else { return rest.is_empty() };
    for p in parts {
        let Some(i) = rest.find(p) else { return false };
        rest = &rest[i + p.len()..];
    }
    rest.ends_with(last)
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
        let state = |window: &str| -> State {
            let s = format!(
                r#"{{"monitors": [{{"name": "A", "width": 100, "height": 100,
                    "viewport": {{"x": 0, "y": 0, "zoom": 1}}, "tags": [{{"n": 1, "active": true}}, {{"n": 2, "active": false}}]}}],
                "windows": [{{"id": 1, "monitor": "A", {window}}}]}}"#
            );
            serde_json::from_str(&s).unwrap()
        };
        let mut c = Config::default().idle;
        let with = |window: &str| in_use(&state(window), &c);
        assert!(with(r#""tags": 1, "fullscreen": true"#));
        assert!(!with(r#""tags": 1, "fullscreen": false"#));
        assert!(!with(r#""tags": 2, "fullscreen": true"#), "on a tag that does not show");
        assert!(!with(r#""tags": 1, "fullscreen": true, "minimized": true"#));
        (c.fullscreen, c.awake) = (true, vec!["steam_app_*".into()]);
        let with = |window: &str| in_use(&state(window), &c);
        assert!(!with(r#""tags": 1, "fullscreen": true"#));
        let game = r#""tags": 1, "width": 50, "height": 50, "scale": 1, "app_id": "steam_app_7""#;
        assert!(with(&format!(r#"{game}, "x": 90, "y": 0"#)));
        assert!(!with(&format!(r#"{game}, "x": 110, "y": 0"#)), "beside the screen");
    }

    #[test]
    fn names_with_stars() {
        assert!(fits("mpv", "MPV") && !fits("mpv", "mpv2") && !fits("mpv", "xmpv"));
        assert!(
            fits("*", "") && fits("steam_app_*", "steam_app_1") && fits("*.mpv", "io.mpv") && fits("a*b*c", "a1b2c")
        );
        assert!(!fits("a*b*c", "a1c") && !fits("ab*bc", "abc"));
    }
}

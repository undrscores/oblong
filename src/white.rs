//! How bright white is in HDR mode, per monitor: a monitor remembers its own brightness, but this is uwc's, and uwc
//! starts with what its config says.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long uwc may take to say that it did what it was asked.
const LATE: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Whites {
    file: Option<PathBuf>,
    /// What uwc had for it when it started, and what was wanted instead.
    all: HashMap<String, (f32, f32)>,
    /// What uwc had this time. (A monitor that is not here has not been in HDR mode yet.)
    seen: HashMap<String, f32>,
    /// What uwc was asked to make of it, and has not said yet that it is.
    asked: HashMap<String, (f32, Instant)>,
}

impl Whites {
    pub fn read() -> Self {
        let file = crate::apps::dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong/hdr-brightness"));
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let line = |l: &str| {
            let mut w = l.split(' ');
            Some((w.next()?.to_string(), (w.next()?.parse().ok()?, w.next()?.parse().ok()?)))
        };
        Self { file, all: text.lines().filter_map(line).collect(), ..Self::default() }
    }

    /// It is in HDR mode with this white. Returns what to change that to: what was wanted last time, unless the config
    /// says something else than it did then.
    pub fn is(&mut self, monitor: &str, white: f32) -> Option<f32> {
        if self.seen.contains_key(monitor) {
            return None;
        }
        self.seen.insert(monitor.into(), white);
        let (was, wanted) = *self.all.get(monitor)?;
        if was != white {
            self.all.remove(monitor);
            return None;
        }
        (wanted != white).then_some(wanted)
    }

    /// uwc says that it is `white`. Returns what it is or will be: with a key that repeats, uwc may be telling of a step
    /// before the last one, and the next step would start from there.
    pub fn told(&mut self, monitor: &str, white: f32, now: Instant) -> f32 {
        match self.asked.get(monitor) {
            Some(&(asked, at)) if asked != white && now < at + LATE => asked,
            _ => {
                self.asked.remove(monitor);
                white
            }
        }
    }

    pub fn set(&mut self, monitor: &str, white: f32) {
        self.asked.insert(monitor.into(), (white, Instant::now()));
        let Some(first) = self.seen.get(monitor) else { return };
        self.all.insert(monitor.into(), (*first, white));
    }

    /// (Not for every step of a slider.)
    pub fn write(&self) {
        let Some(file) = &self.file else { return };
        let text: String = self.all.iter().map(|(m, (was, wanted))| format!("{m} {was} {wanted}\n")).collect();
        crate::apps::write(file, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_uwc_says_of_the_step_before_is_not_what_it_is() {
        let mut w = Whites::default();
        let now = Instant::now();
        assert_eq!(w.told("DP-1", 300.0, now), 300.0);
        w.set("DP-1", 280.0);
        w.set("DP-1", 260.0);
        assert_eq!(w.told("DP-1", 280.0, now), 260.0);
        assert_eq!(w.told("DP-2", 280.0, now), 280.0, "another one");
        assert_eq!(w.told("DP-1", 260.0, now), 260.0);
        assert_eq!(w.told("DP-1", 100.0, now), 100.0, "somebody else did that");
        w.set("DP-1", 9000.0);
        assert_eq!(w.told("DP-1", 100.0, now + 3 * LATE), 100.0, "uwc did not want to");
    }

    #[test]
    fn it_is_as_it_was_unless_the_config_changed() {
        let mut w = Whites::default();
        assert_eq!(w.is("DP-1", 203.0), None);
        w.set("DP-1", 150.0);
        assert_eq!(w.is("DP-1", 150.0), None);
        let next = |w: &Whites| Whites { all: w.all.clone(), ..Whites::default() };
        assert_eq!(next(&w).is("DP-1", 203.0), Some(150.0));
        assert_eq!(next(&w).is("DP-2", 203.0), None);
        let mut other = next(&w);
        assert_eq!(other.is("DP-1", 250.0), None, "somebody wrote that in the config");
        assert_eq!(next(&other).is("DP-1", 203.0), None);
    }
}

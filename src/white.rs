//! How bright white is in HDR mode, per monitor: a monitor remembers its own brightness, but this is uwc's, and uwc
//! starts with what its config says.

use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Default)]
pub struct Whites {
    file: Option<PathBuf>,
    /// What uwc had for it when it started, and what was wanted instead.
    all: HashMap<String, (f32, f32)>,
    /// What uwc had this time. (A monitor that is not here has not been in HDR mode yet.)
    seen: HashMap<String, f32>,
}

impl Whites {
    pub fn read() -> Self {
        let file = crate::apps::dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong/hdr-brightness"));
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let line = |l: &str| {
            let mut w = l.split(' ');
            Some((w.next()?.to_string(), (w.next()?.parse().ok()?, w.next()?.parse().ok()?)))
        };
        Self { file, all: text.lines().filter_map(line).collect(), seen: HashMap::new() }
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

    pub fn set(&mut self, monitor: &str, white: f32) {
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

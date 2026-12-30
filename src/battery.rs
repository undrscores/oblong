//! The battery of a laptop, from the kernel. A computer without one is never asked again.

use std::path::{Path, PathBuf};
use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::channel::Sender;

/// How often it is looked at.
const EVERY: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Battery {
    /// In %.
    pub full: u32,
    /// It is not being used up.
    pub plugged: bool,
}

/// (The variable is for tests.)
pub fn start(to: Sender<Battery>) {
    let dir = std::env::var_os("OBLONG_POWER_SUPPLY").map_or("/sys/class/power_supply".into(), PathBuf::from);
    let Some(mut was) = read(&dir) else { return };
    // (A thread: some batteries take long to answer.)
    std::thread::spawn(move || {
        let mut go_on = to.send(was).is_ok();
        while go_on {
            std::thread::sleep(EVERY);
            if let Some(now) = read(&dir).filter(|n| *n != was) {
                was = now;
                go_on = to.send(now).is_ok();
            }
        }
    });
}

/// All that the computer itself runs on, together.
fn read(dir: &Path) -> Option<Battery> {
    let (mut full, mut n, mut plugged) = (0, 0, true);
    for d in std::fs::read_dir(dir).ok()?.flatten().map(|d| d.path()) {
        let get = |name: &str| std::fs::read_to_string(d.join(name)).map(|s| s.trim().to_string()).unwrap_or_default();
        // (Those of mice and headphones say that they are of a device.)
        if get("type") != "Battery" || get("scope") == "Device" {
            continue;
        }
        let Ok(percent) = get("capacity").parse::<u32>() else { continue };
        full += percent.min(100);
        n += 1;
        plugged &= get("status") != "Discharging";
    }
    (n > 0).then(|| Battery { full: full / n, plugged })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_the_computer() {
        let dir = std::env::temp_dir().join(format!("oblong-battery-{}", std::process::id()));
        let write = |of: &str, name: &str, text: &str| {
            std::fs::create_dir_all(dir.join(of)).unwrap();
            std::fs::write(dir.join(of).join(name), text).unwrap();
        };
        write("AC", "type", "Mains\n");
        assert_eq!(read(&dir), None);
        for (name, text) in [("type", "Battery\n"), ("scope", "Device\n"), ("capacity", "3\n")] {
            write("mouse", name, text);
        }
        assert_eq!(read(&dir), None);
        for (name, text) in [("type", "Battery\n"), ("status", "Discharging\n"), ("capacity", "57\n")] {
            write("BAT0", name, text);
        }
        let got = read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, Some(Battery { full: 57, plugged: false }));
    }
}

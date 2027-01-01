//! What the bar says of the computer itself: how busy the processor is, how much memory is in use, and how warm the
//! video card is. Read in a thread, and only while the bar is there to see.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

/// The items of the bar that are this.
pub const ITEMS: [&str; 3] = ["cpu", "memory", "gpu"];

/// How long the processor has worked and how long there was, as it was asked last.
static BEFORE: Mutex<Option<(u64, u64)>> = Mutex::new(None);

/// What one of [`ITEMS`] shows; empty: nothing is known.
pub fn text(item: &str) -> String {
    match item {
        "cpu" => cpu().map(|p| t!("cpu {}%", p)),
        "memory" => read("/proc/meminfo").and_then(|t| used(&t)).map(|g| t!("mem {}G", format!("{g:.1}"))),
        "gpu" => warmth(Path::new("/sys/class/drm")).or_else(nvidia).map(|d| t!("gpu {}°", d)),
        _ => None,
    }
    .unwrap_or_default()
}

fn read(file: &str) -> Option<String> {
    std::fs::read_to_string(file).ok()
}

/// Of all processors together since the last time: the first time over a moment.
fn cpu() -> Option<u64> {
    let now = || read("/proc/stat").and_then(|t| times(&t));
    let before = *BEFORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = match before {
        Some(b) => b,
        None => {
            let first = now()?;
            std::thread::sleep(Duration::from_millis(200));
            first
        }
    };
    let after = now()?;
    *BEFORE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(after);
    share(before, after)
}

/// Worked and all, from the first line of `/proc/stat`: user, nice, system, idle, iowait, irq, softirq, steal.
fn times(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let n: Vec<u64> = line.split_whitespace().take(8).filter_map(|n| n.parse().ok()).collect();
    let all: u64 = n.iter().sum();
    Some((all.checked_sub(n.get(3)? + n.get(4)?)?, all))
}

/// All that the processors had, worked or not.
pub fn ticks() -> Option<u64> {
    read("/proc/stat").and_then(|t| times(&t)).map(|t| t.1)
}

fn share(before: (u64, u64), after: (u64, u64)) -> Option<u64> {
    let all = after.1.checked_sub(before.1).filter(|a| *a > 0)?;
    Some((after.0.saturating_sub(before.0) * 100 + all / 2) / all)
}

/// GB in use: all but what programs can still get.
fn used(meminfo: &str) -> Option<f64> {
    let kb = |name: &str| meminfo.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse().ok());
    let (all, free): (u64, u64) = (kb("MemTotal:")?, kb("MemAvailable:")?);
    Some(all.saturating_sub(free) as f64 / (1024.0 * 1024.0))
}

/// Degrees of the warmest video card that the kernel knows the warmth of.
fn warmth(drm: &Path) -> Option<i64> {
    let dirs = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let cards = dirs(drm).into_iter().filter(|c| {
        c.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("card")?.parse::<u32>().ok()).is_some()
    });
    let sensors = cards.flat_map(|c| dirs(&c.join("device/hwmon")));
    let each = sensors.filter_map(|s| std::fs::read_to_string(s.join("temp1_input")).ok()?.trim().parse::<i64>().ok());
    each.max().map(|thousandths| thousandths / 1000)
}

/// NVIDIA's own driver only says it to its program.
fn nvidia() -> Option<i64> {
    let mut c = Command::new("nvidia-smi");
    c.args(["--query-gpu=temperature.gpu", "--format=csv,noheader"]).stdin(Stdio::null()).stderr(Stdio::null());
    let out = c.output().ok().filter(|o| o.status.success())?;
    String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.trim().parse().ok()).max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_and_full() {
        let a = times("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 1 2 3 4\n").unwrap();
        let b = times("cpu  200 0 150 800 100 0 0 0 0 0\n").unwrap();
        assert_eq!((a, share(a, b), share(b, b)), ((200, 1000), Some(60), None));
        let memory = "MemTotal:       16777216 kB\nMemFree: 1 kB\nMemAvailable:   12582912 kB\n";
        assert_eq!((used(memory), used("")), (Some(4.0), None));
    }

    #[test]
    fn the_warmest_card() {
        let dir = std::env::temp_dir().join(format!("oblong-drm-{}", std::process::id()));
        for (card, heat) in [("card0", "41000"), ("card1", "55500"), ("card1-DP-1", "99000"), ("renderD128", "99000")] {
            let at = dir.join(card).join("device/hwmon/hwmon3");
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("temp1_input"), format!("{heat}\n")).unwrap();
        }
        assert_eq!(warmth(&dir), Some(55));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(warmth(&dir), None);
    }
}

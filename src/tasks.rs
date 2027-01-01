//! What runs on the computer, and how much of the processor and the memory it takes: programs, not processes, because a
//! browser has dozens of those. Read in a thread, and only while somebody looks at the list.

use std::collections::{BTreeMap, HashMap};
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

use rustix::io::Errno;
use rustix::process::{pidfd_open, pidfd_send_signal, Pid, PidfdFlags, Signal};

/// How often it is read.
const EVERY: Duration = Duration::from_secs(2);
/// Until the first time that something is known of the processor.
const FIRST: Duration = Duration::from_millis(300);

/// Without these the session ends, or a part of it that everything else needs.
const VITAL: [&str; 17] = [
    "uwc",
    "oblong",
    "systemd",
    "dbus-daemon",
    "dbus-broker",
    "dbus-broker-launch",
    "Xwayland",
    "pipewire",
    "pipewire-pulse",
    "wireplumber",
    "xdg-desktop-portal",
    "xdg-desktop-portal-wlr",
    "greetd",
    "sddm",
    "sddm-helper",
    "login",
    "agetty",
];
/// What runs a file of somebody else: that one is the program.
const RUNNERS: [&str; 9] = ["python", "node", "perl", "ruby", "java", "electron", "bash", "sh", "dash"];

/// A process, as /proc has it.
#[derive(Clone, PartialEq, Debug, Default)]
struct One {
    pid: i32,
    parent: i32,
    /// When it began: another one may get its number later.
    began: u64,
    /// Ticks of the processor it has had.
    ticks: u64,
    name: String,
    ours: bool,
    memory: u64,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Task {
    pub name: String,
    /// Somebody else's: the system's.
    pub ours: bool,
    /// % of all processors together.
    pub busy: f32,
    /// Bytes that are its own.
    pub memory: u64,
    /// Its processes: which, when they began, and whether another one of it started them.
    processes: Vec<(i32, u64, bool)>,
}

/// From `/proc/PID/stat`: parent, ticks, and when it began. (Its name is between brackets and may have any in it.)
fn stat(text: &str) -> Option<(i32, u64, u64)> {
    let rest: Vec<&str> = text.rsplit_once(')')?.1.split_whitespace().collect();
    let n = |i: usize| rest.get(i)?.parse::<u64>().ok();
    Some((rest.get(1)?.parse().ok()?, n(11)? + n(12)?, n(19)?))
}

/// From `/proc/PID/status`: whose it is, and the bytes that only it has. None: a part of the kernel.
fn status(text: &str) -> Option<(u32, u64)> {
    let of =
        |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok());
    Some((of("Uid:")? as u32, (of("RssAnon:")? + of("VmSwap:").unwrap_or(0)) * 1024))
}

/// What a program is called, by its file, the name it gave itself, and what it was started with.
fn called(exe: Option<&str>, comm: &str, arguments: &[&str]) -> String {
    let last = |s: &str| s.rsplit(['/', '\\']).next().unwrap_or(s).to_string();
    // (Games for Windows: the file is that of Wine.)
    if comm.to_lowercase().ends_with(".exe") {
        return comm.into();
    }
    let Some(exe) = exe else { return comm.into() };
    let exe = last(exe.trim_end_matches(" (deleted)"));
    // (Nix: `.firefox-wrapped` is firefox.)
    let exe = exe.strip_prefix('.').and_then(|e| e.strip_suffix("-wrapped")).map_or(exe.clone(), Into::into);
    let bare = exe.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if RUNNERS.contains(&bare) {
        let file = arguments.iter().skip(1).find(|a| !a.starts_with('-'));
        // (`sh -c "..."` is no file.)
        if let Some(f) = file.filter(|f| !f.contains(' ') && !arguments.contains(&"-c")) {
            return last(f);
        }
    }
    exe
}

fn read(pid: i32, me: u32) -> Option<One> {
    let file = |name: &str| std::fs::read(format!("/proc/{pid}/{name}")).ok();
    let text = |name: &str| file(name).map(|t| String::from_utf8_lossy(&t).into_owned());
    let (uid, memory) = status(&text("status")?)?;
    let (parent, ticks, began) = stat(&text("stat")?)?;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    let arguments = text("cmdline").unwrap_or_default();
    let arguments: Vec<&str> = arguments.split('\0').filter(|a| !a.is_empty()).collect();
    let name = called(exe.as_ref().and_then(|e| e.to_str()), text("comm")?.trim(), &arguments);
    Some(One { pid, parent, began, ticks, name, ours: uid == me, memory })
}

fn all() -> Vec<One> {
    let me = std::fs::metadata("/proc/self").map_or(0, |m| m.uid());
    let dirs = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    dirs.filter_map(|d| read(d.file_name().to_str()?.parse().ok()?, me)).collect()
}

/// `ticks`: that there were since `before`, which has those of each process then.
fn together(now: &[One], before: &HashMap<(i32, u64), u64>, ticks: u64) -> Vec<Task> {
    let mut all: BTreeMap<(String, bool), Task> = BTreeMap::new();
    for p in now {
        let t = all.entry((p.name.clone(), p.ours)).or_default();
        (t.name, t.ours) = (p.name.clone(), p.ours);
        let had = before.get(&(p.pid, p.began)).copied().unwrap_or(p.ticks);
        t.busy += p.ticks.saturating_sub(had) as f32 * 100.0 / ticks.max(1) as f32;
        t.memory += p.memory;
        let of_it = now.iter().any(|o| o.pid == p.parent && o.name == p.name && o.ours == p.ours);
        t.processes.push((p.pid, p.began, of_it));
    }
    all.into_values().collect()
}

/// Tells what runs, until `enough`.
pub fn watch(enough: Arc<AtomicBool>, tell: impl Fn(Vec<Task>) + Send + 'static) {
    std::thread::spawn(move || {
        let ticks = || crate::stats::ticks().unwrap_or(0);
        let (mut before, mut then) = (HashMap::new(), ticks());
        let mut wait = FIRST;
        loop {
            let (now, at) = (all(), ticks());
            if enough.load(Relaxed) {
                return;
            }
            tell(together(&now, &before, at.saturating_sub(then)));
            (before, then) = (now.iter().map(|p| ((p.pid, p.began), p.ticks)).collect(), at);
            std::thread::sleep(wait);
            wait = EVERY;
        }
    });
}

impl Task {
    pub fn is_vital(&self) -> bool {
        !self.ours || VITAL.contains(&self.name.as_str())
    }

    pub fn many(&self) -> usize {
        self.processes.len()
    }

    /// Asks it to stop, or (`force`) does not ask.
    pub fn end(&self, force: bool) -> Result<(), String> {
        let signal = if force { Signal::KILL } else { Signal::TERM };
        // (Asked, the first process of it ends the others itself, and in order.)
        let whom = self.processes.iter().filter(|p| force || !p.2);
        let mut wrong = None;
        for (pid, began, _) in whom {
            let Some(id) = Pid::from_raw(*pid) else { continue };
            let Ok(fd) = pidfd_open(id, PidfdFlags::empty()) else { continue };
            // (From here on it is this one, whatever happens. It may have been another one's number before.)
            let now = std::fs::read(format!("/proc/{pid}/stat")).ok();
            let now = now.and_then(|t| stat(&String::from_utf8_lossy(&t)));
            if now.is_none_or(|n| n.2 != *began) {
                continue;
            }
            match pidfd_send_signal(&fd, signal) {
                Ok(()) | Err(Errno::SRCH) => (),
                Err(Errno::PERM) => wrong = Some(t!("{} is the system's: you cannot end it here", self.name)),
                Err(e) => wrong = Some(format!("{}: {e}", self.name)),
            }
        }
        wrong.map_or(Ok(()), Err)
    }
}

/// "312M", "1.4G": always as wide, so that they are below each other.
pub fn size(bytes: u64) -> String {
    let m = bytes as f64 / (1024.0 * 1024.0);
    let text = if m < 1000.0 { format!("{m:.0}M") } else { format!("{:.1}G", m / 1024.0) };
    pad(&text, 5)
}

/// With spaces that are as wide as a digit.
pub fn pad(text: &str, to: usize) -> String {
    let missing = to.saturating_sub(text.chars().count());
    "\u{2007}".repeat(missing) + text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_is_called() {
        let c =
            |exe: &str, comm: &str, arguments: &[&str]| called(Some(exe).filter(|e| !e.is_empty()), comm, arguments);
        assert_eq!(
            c("/usr/lib/firefox/firefox", "Isolated Web Co", &["/usr/lib/firefox/firefox", "-child"]),
            "firefox"
        );
        assert_eq!(c("/nix/store/x/bin/.kitty-wrapped", ".kitty-wrapped", &["kitty"]), "kitty");
        assert_eq!(c("/usr/bin/foot (deleted)", "foot", &["foot"]), "foot");
        assert_eq!(c("/p/wine64-preloader", "Game.exe", &["C:\\Game.exe"]), "Game.exe");
        assert_eq!(c("/usr/bin/python3.12", "python3", &["python3", "-u", "/home/me/tool.py", "x"]), "tool.py");
        assert_eq!(c("/usr/bin/bash", "bash", &["bash"]), "bash");
        assert_eq!(c("/usr/bin/bash", "sh", &["sh", "-c", "sleep 5"]), "bash");
        assert_eq!(c("", "nix-daemon", &[]), "nix-daemon");
    }

    #[test]
    fn what_proc_says() {
        let line = "42 (a (b) c) S 7 42 42 0 -1 4194560 1 2 3 4 100 50 0 0 20 0 1 0 9000 1 2 3";
        assert_eq!(stat(line), Some((7, 150, 9000)));
        let text = "Name:\tx\nUid:\t1000\t1000\nVmRSS:\t 900 kB\nRssAnon:\t 500 kB\nVmSwap:\t 12 kB\n";
        assert_eq!(status(text), Some((1000, 512 * 1024)));
        assert_eq!(status("Name:\tkthreadd\nUid:\t0\n"), None);
    }

    #[test]
    fn processes_of_one_program_are_one() {
        let one = |pid, parent, ticks, name: &str, ours| One {
            pid,
            parent,
            began: 5,
            ticks,
            name: name.into(),
            ours,
            memory: 1 << 20,
        };
        let now = [
            one(1, 0, 50, "web", true),
            one(2, 1, 130, "web", true),
            one(3, 1, 9, "web", false),
            one(4, 1, 7, "new", true),
        ];
        let before = HashMap::from([((1, 5), 40), ((2, 5), 100), ((3, 5), 9), ((4, 4), 0)]);
        let all = together(&now, &before, 200);
        assert_eq!(all.len(), 3);
        // (One that has just begun, with the number of an old one, has done nothing yet.)
        assert_eq!((all[0].name.as_str(), all[0].busy), ("new", 0.0));
        let web = all.iter().find(|t| t.name == "web" && t.ours).unwrap();
        assert_eq!((web.busy, web.memory, web.many()), (20.0, 2 << 20, 2));
        assert_eq!(web.processes, [(1, 5, false), (2, 5, true)]);
        assert!(all.iter().any(|t| t.name == "web" && t.is_vital()) && !web.is_vital());
    }

    #[test]
    fn ends_the_right_one() {
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id() as i32;
        let began = stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap()).unwrap().2;
        let task =
            |began| Task { name: "sleep".into(), ours: true, processes: vec![(pid, began, false)], ..Task::default() };
        task(began + 1).end(true).unwrap();
        assert!(child.try_wait().unwrap().is_none(), "another one with that number");
        task(began).end(false).unwrap();
        assert!(!child.wait().unwrap().success());
        task(began).end(true).unwrap();
    }

    #[test]
    fn sizes() {
        assert_eq!(
            (size(312 << 20).trim_start_matches('\u{2007}'), size(1434 << 20).trim_start_matches('\u{2007}')),
            ("312M", "1.4G")
        );
        assert_eq!(size(5 << 20).chars().count(), size(3 << 30).chars().count());
    }
}

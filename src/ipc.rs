//! `oblong COMMAND`: a word to the oblong that runs, over a socket in the runtime directory.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

use crate::config::time;
use crate::controls::Level;
use crate::media;
use crate::presets;
use crate::reminders::Reminder;
use crate::shell::Of;

/// Every command, for `--help`.
pub const COMMANDS: [(&str, &str); 44] = [
    ("bar [show|hide]", "have the bar on the screen always, or not (without a word: the other of the two)"),
    ("launcher", "start an application, or put the launcher away"),
    ("controls", "volume, speakers, microphone, brightness, HDR and night light, or put them away"),
    ("volume +5|-5|50|mute", "louder, softer, this much, or silent and back (in %); `mute on` and `mute off` too"),
    ("microphone +5|-5|50|mute", "the same for the microphone"),
    ("brightness +5|-5|50", "of the monitor that the pointer is on (in HDR mode: how bright white is)"),
    ("hdr [on|off]", "HDR mode on the monitor that the pointer is on"),
    ("night [on|off]", "the night light, until the schedule says something else"),
    ("media toggle|next|previous", "what plays: go on or pause, the next one, the one before; `play` and `pause` too"),
    ("awake [on|off|TIME]", "do not dim, lock or turn off the screen: until it is off again, or for a time like 45m"),
    ("timer TIME [TEXT]", "say it when the time is up: 10m, 1h, or a clock time like 18:30; alone it lists them"),
    ("timer stop", "stop the next one"),
    ("remind [DAY] TIME TEXT", "say it then, also after a restart: remind friday 9:00 bins; alone it lists them"),
    ("remind stop", "forget the next one"),
    ("calendar", "the month, or put it away"),
    ("notifications", "those you missed, or put them away"),
    ("dismiss", "you have seen the notifications that show"),
    ("game [on|off]", "game mode: do not disturb, no bar, the fast power profile; by itself with games that it knows"),
    ("quiet [on|off]", "do not disturb: only urgent notifications show, the others are in the list"),
    ("lock", "lock the screen; it is locked when this returns"),
    ("power", "lock, log out, restart or shut down"),
    ("tray", "programs that go on without a window, and their menus"),
    ("network", "wireless networks, cables and tunnels: connect, disconnect"),
    ("bluetooth", "devices: connect, disconnect, pair new ones"),
    ("clipboard", "what you copied: type to search, Enter copies it again"),
    (
        "screenshot",
        "... of a part or a window that you choose; or: screenshot screen, screenshot window; with edit: draw on it first; with 3s: later",
    ),
    ("screenshot text", "copy the text in a part or a window that you choose (tesseract reads it)"),
    ("record [screen|part]", "make a film of the screen, or of a part that you choose; once more ends it"),
    ("color", "copy the color of a point on the screen"),
    ("canvas", "the map of the canvas, or put it away"),
    ("keys", "what every key does: type to search"),
    ("wallpaper [next|previous|random]", "the pictures of your wallpaper folder; or another one at once"),
    ("rules", "a program of a window that is open: on which tag it opens, whether it floats and so on, from now on"),
    ("tasks [memory]", "the programs that run, those first that take most of the processor or of the memory, to end one"),
    ("presets", "the list of what was saved with `preset save`, to bring one back"),
    ("preset [NAME]", "bring back the windows, zones, bookmarks and view that were saved under this name; alone it prints the presets"),
    ("preset save NAME", "remember which windows are open and where, and the places on the canvas"),
    ("preset forget NAME", "take that away"),
    ("choose [TITLE]", "a list of the lines that it reads; prints the one you choose: ls | oblong choose File"),
    ("share", "the same for xdg-desktop-portal-wlr, which asks what a program may see of the screen"),
    ("set 'SETTINGS'", "change settings until the config is read again: set 'bar height=40'"),
    ("reload", "read the config again (saving it does that too)"),
    ("state", "what is on the screen, as JSON"),
    ("quit", "end oblong"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Change {
    /// 1 is 100%.
    By(f32),
    To(f32),
    Mute(Option<bool>),
}

impl Change {
    fn parse(s: &str) -> Option<Self> {
        let number = s.trim_end_matches('%').parse::<f32>().ok().filter(|n| n.abs() <= 1000.0).map(|n| n / 100.0);
        Some(match s {
            "mute" => Self::Mute(None),
            "mute on" => Self::Mute(Some(true)),
            "mute off" => Self::Mute(Some(false)),
            _ if s.starts_with(['+', '-']) => Self::By(number?),
            _ => Self::To(number?),
        })
    }
}

/// How long the screen stays on without use.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Awake {
    On,
    Off,
    For(Duration),
}

/// What there is to choose from.
#[derive(Clone, PartialEq, Debug)]
pub struct Choice {
    pub title: String,
    /// Each with what is at the other end of the line.
    pub rows: Vec<(String, String)>,
    /// A program asks what it may see, while somebody may be doing something else. This is what tells the rows apart,
    /// whatever the windows are called by then; empty for any other choice.
    pub shares: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Request {
    /// None: the other way around.
    Bar(Option<bool>),
    Launcher,
    Canvas,
    Controls,
    Level(Level, Change),
    Hdr(Option<bool>),
    Night(Option<bool>),
    Media(media::Do),
    Awake(Option<Awake>),
    /// How long, as it was written, and what for. None: only say which there are.
    Timer(Option<(Duration, String, String)>),
    StopTimer,
    /// None: only say which there are.
    Remind(Option<Reminder>),
    StopReminder,
    Calendar,
    Notifications,
    Dismiss,
    Quiet(Option<bool>),
    Game(Option<bool>),
    Lock,
    Power,
    Tray,
    Network,
    Bluetooth,
    Clipboard,
    Keys,
    /// None: the list of them; or so many further than the one that shows.
    Wallpaper(Option<isize>),
    /// Of what, whether it is drawn on first, and after how long.
    Screenshot(Of, bool, Duration),
    ReadText,
    Rules,
    Presets,
    Tasks {
        by_memory: bool,
    },
    Preset(presets::Do),
    /// Of a part that is chosen first; None: end it, or of the monitor.
    Record(Option<Of>),
    Color,
    /// The answer comes when something is chosen.
    Choose(Choice),
    Set(String),
    Reload,
    State,
    Quit,
}

impl Request {
    pub fn parse(line: &str) -> Result<Self, String> {
        let (word, rest) = line.trim().split_once(char::is_whitespace).unwrap_or((line.trim(), ""));
        let level = |l| Change::parse(rest.trim()).map(|c| Self::Level(l, c));
        let wrong =
            || format!("`{word}` takes +5, -5, 50 or the like{}", if word == "brightness" { "" } else { ", or mute" });
        Ok(match (word, rest.trim()) {
            ("volume", _) => level(Level::Volume).ok_or_else(wrong)?,
            ("microphone", _) => level(Level::Microphone).ok_or_else(wrong)?,
            ("brightness", r) if !r.starts_with("mute") => level(Level::Brightness).ok_or_else(wrong)?,
            ("controls", "") => Self::Controls,
            ("hdr", "") => Self::Hdr(None),
            ("hdr", "on") => Self::Hdr(Some(true)),
            ("hdr", "off") => Self::Hdr(Some(false)),
            ("notifications", "") => Self::Notifications,
            ("dismiss", "") => Self::Dismiss,
            ("quiet", "") => Self::Quiet(None),
            ("quiet", "on") => Self::Quiet(Some(true)),
            ("quiet", "off") => Self::Quiet(Some(false)),
            ("game", "") => Self::Game(None),
            ("game", "on") => Self::Game(Some(true)),
            ("game", "off") => Self::Game(Some(false)),
            ("night", "") => Self::Night(None),
            ("night", "on") => Self::Night(Some(true)),
            ("night", "off") => Self::Night(Some(false)),
            ("bar", "") => Self::Bar(None),
            ("bar", "show") => Self::Bar(Some(true)),
            ("bar", "hide") => Self::Bar(Some(false)),
            ("launcher", "") => Self::Launcher,
            ("power", "") => Self::Power,
            ("tray", "") => Self::Tray,
            ("network", "") => Self::Network,
            ("bluetooth", "") => Self::Bluetooth,
            ("clipboard", "") => Self::Clipboard,
            ("keys", "") => Self::Keys,
            ("wallpaper", "") => Self::Wallpaper(None),
            ("wallpaper", "next") => Self::Wallpaper(Some(1)),
            ("wallpaper", "previous") => Self::Wallpaper(Some(-1)),
            ("wallpaper", "random") => Self::Wallpaper(Some(0)),
            ("wallpaper", _) => return Err("`wallpaper` takes next, previous, random or nothing".into()),
            ("screenshot", "text") => Self::ReadText,
            ("rules", "") => Self::Rules,
            ("tasks", "" | "memory") => Self::Tasks { by_memory: rest.trim() == "memory" },
            ("presets", "") => Self::Presets,
            ("preset", "") => Self::Preset(presets::Do::List),
            ("preset", words) => {
                let (what, name) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
                let name = name.trim().to_string();
                Self::Preset(match (what, name.is_empty()) {
                    ("save", false) => presets::Do::Save(name),
                    ("forget", false) => presets::Do::Forget(name),
                    ("save" | "forget", true) => return Err(format!("preset {what} NAME")),
                    _ => presets::Do::Bring(words.into()),
                })
            }
            ("screenshot", words) => {
                let mut words: Vec<_> = words.split_whitespace().collect();
                let after = words.last().and_then(|w| time(w));
                words.truncate(words.len() - usize::from(after.is_some()));
                let edit = words.pop_if(|w| *w == "edit").is_some();
                let of = match words[..] {
                    [] => Of::Part,
                    ["screen"] => Of::Screen,
                    ["window"] => Of::Window,
                    _ => return Err("screenshot, screenshot screen or screenshot window; then edit, to draw on it; and a time, like 3s".into()),
                };
                Self::Screenshot(of, edit, after.unwrap_or_default())
            }
            ("record", "") => Self::Record(None),
            ("record", "screen") => Self::Record(Some(Of::Screen)),
            ("record", "part") => Self::Record(Some(Of::Part)),
            ("color", "") => Self::Color,
            ("media", "toggle") => Self::Media(media::Do::Toggle),
            ("media", "play") => Self::Media(media::Do::Play),
            ("media", "pause") => Self::Media(media::Do::Pause),
            ("media", "next") => Self::Media(media::Do::Next),
            ("media", "previous") => Self::Media(media::Do::Previous),
            ("media", _) => return Err("`media` takes toggle, play, pause, next or previous".into()),
            ("awake", "") => Self::Awake(None),
            ("awake", "on") => Self::Awake(Some(Awake::On)),
            ("awake", "off") => Self::Awake(Some(Awake::Off)),
            ("awake", t) => Self::Awake(Some(Awake::For(time(t).ok_or("`awake` takes on, off, or a time like 45m")?))),
            ("timer", "") => Self::Timer(None),
            ("timer", "stop") => Self::StopTimer,
            ("timer", words) => {
                let (when, text) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
                let after = time(when).or_else(|| until(when, &jiff::Zoned::now()));
                let after = after.ok_or(format!("`{when}` is no time: 90s, 10m, 1h, or a clock time like 18:30"))?;
                Self::Timer(Some((after, when.into(), text.trim().into())))
            }
            ("remind", "") => Self::Remind(None),
            ("remind", "stop") => Self::StopReminder,
            ("remind", words) => {
                let r = crate::reminders::parse(words, &jiff::Zoned::now());
                let wants = "`remind` takes when and what: remind 15:00 call mom, remind friday 9:00 bins";
                Self::Remind(Some(r.ok_or(wants)?))
            }
            ("calendar", "") => Self::Calendar,
            ("lock", "") => Self::Lock,
            ("canvas", "") => Self::Canvas,
            (word @ ("choose" | "share"), all) => {
                let mut all = all.split(NEXT);
                let title = all.next().unwrap_or("").trim().to_string();
                let mut c =
                    Choice { title, rows: all.map(|r| (r.into(), String::new())).collect(), shares: Vec::new() };
                if word == "share" {
                    c.title = "Share".into();
                    c.shares = c.rows.iter().map(|r| r.0.rsplit_once(" (").map_or(&*r.0, |r| r.1).into()).collect();
                    c.rows = c.rows.iter().map(|r| shared(&r.0)).collect();
                }
                Self::Choose(c)
            }
            ("set", s) if !s.is_empty() => Self::Set(s.into()),
            ("reload", "") => Self::Reload,
            ("state", "") => Self::State,
            ("quit", "") => Self::Quit,
            _ => return Err(format!("there is no command `{}` (oblong --help lists them)", line.trim())),
        })
    }
}

/// Between the lines of `choose`.
const NEXT: char = '\u{1e}';

/// How long it is until the clock says this, today or tomorrow.
fn until(clock: &str, now: &jiff::Zoned) -> Option<Duration> {
    let (h, m) = clock.split_once(':')?;
    let at = |day: jiff::Zoned| {
        day.with().hour(h.parse().ok()?).minute(m.parse().ok()?).second(0).subsec_nanosecond(0).build().ok()
    };
    let today = at(now.clone())?;
    let then = if today > *now { today } else { at(now.tomorrow().ok()?)? };
    Duration::try_from(now.duration_until(&then)).ok()
}

/// One for each uwc.
pub fn path() -> Result<PathBuf, String> {
    let set = |name: &str| std::env::var_os(name).ok_or(format!("{name} is not set: is this a session of uwc?"));
    let display = set("WAYLAND_DISPLAY")?;
    let display = PathBuf::from(&display).file_name().unwrap_or(&display).to_string_lossy().into_owned();
    Ok(PathBuf::from(set("XDG_RUNTIME_DIR")?).join(format!("oblong-{display}.sock")))
}

pub fn listen() -> Result<UnixListener, String> {
    let path = path()?;
    if UnixStream::connect(&path).is_ok() {
        return Err("oblong runs already".into());
    }
    // One that ended without cleaning up.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(listener)
}

pub fn close() {
    if let Ok(path) = path() {
        let _ = std::fs::remove_file(path);
    }
}

/// The question of someone who has just connected. They ask at once, or not at all: nothing waits long for them.
pub fn read(from: &UnixStream) -> Option<String> {
    from.set_nonblocking(false).ok()?;
    from.set_read_timeout(Some(Duration::from_millis(200))).ok()?;
    from.set_write_timeout(Some(Duration::from_millis(200))).ok()?;
    let mut line = String::new();
    BufReader::new(from.take(65536)).read_line(&mut line).ok()?;
    line.ends_with('\n').then_some(line)
}

/// Ask the oblong that runs.
pub fn ask(command: &str) -> Result<String, String> {
    let mut s = UnixStream::connect(path()?).map_err(|_| "oblong does not run in this session")?;
    // (`set` may have several lines; a new line ends the question.)
    let line = command.lines().collect::<Vec<_>>().join("; ");
    let mut answer = String::new();
    s.write_all(format!("{line}\n").as_bytes())
        .and_then(|()| s.read_to_string(&mut answer))
        .map_err(|e| e.to_string())?;
    match answer.strip_prefix("error: ") {
        Some(e) => Err(e.trim_end().into()),
        None => Ok(answer),
    }
}

/// The number of the row that somebody chose, if they did. The command is `share`, or `choose` with a title.
pub fn choose(command: &str, rows: &[&str]) -> Result<Option<usize>, String> {
    let clean = |s: &str| s.replace(|c: char| c.is_control(), " ");
    let all: String = rows.iter().map(|r| format!("{NEXT}{}", clean(r))).collect();
    Ok(ask(&format!("{} {all}", clean(command)))?.trim().parse().ok())
}

/// How a line of xdg-desktop-portal-wlr is shown: "Monitor: DP-1 and what it is", "Window: its title (some number)".
fn shared(line: &str) -> (String, String) {
    let Some(w) = line.strip_prefix("Window: ") else {
        return (line.strip_prefix("Monitor: ").unwrap_or(line).into(), "monitor".into());
    };
    let title = w.rsplit_once(" (").map_or(w, |w| w.0).trim();
    (if title.is_empty() { "without a title" } else { title }.into(), "window".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(Request::parse("bar show\n"), Ok(Request::Bar(Some(true))));
        assert_eq!(Request::parse("set bar  height=4"), Ok(Request::Set("bar  height=4".into())));
        assert_eq!(Request::parse("volume +5"), Ok(Request::Level(Level::Volume, Change::By(0.05))));
        assert_eq!(Request::parse("brightness 50%"), Ok(Request::Level(Level::Brightness, Change::To(0.5))));
        let s = Duration::from_secs;
        assert_eq!(Request::parse("screenshot window 3s"), Ok(Request::Screenshot(Of::Window, false, s(3))));
        assert_eq!(Request::parse("screenshot edit"), Ok(Request::Screenshot(Of::Part, true, s(0))));
        assert_eq!(Request::parse("screenshot screen edit 3s"), Ok(Request::Screenshot(Of::Screen, true, s(3))));
        assert_eq!(
            Request::parse("timer 10m  green tea"),
            Ok(Request::Timer(Some((s(600), "10m".into(), "green tea".into()))))
        );
        assert_eq!(Request::parse("awake 45m"), Ok(Request::Awake(Some(Awake::For(s(2700))))));
        let two = vec![("a b".into(), String::new()), ("d".into(), String::new())];
        let two = Choice { title: "Of two".into(), rows: two, shares: Vec::new() };
        assert_eq!(Request::parse("choose Of two \u{1e}a b\u{1e}d"), Ok(Request::Choose(two)));
        let row = |a: &str, b: &str| (a.to_string(), b.to_string());
        let what = Choice {
            title: "Share".into(),
            rows: vec![row("DP-1 Dell", "monitor"), row("Mail (2)", "window")],
            shares: vec!["Monitor: DP-1 Dell".into(), "a8f)".into()],
        };
        let asked = Request::parse("share \u{1e}Monitor: DP-1 Dell\u{1e}Window: Mail (2) (a8f)");
        assert_eq!(asked, Ok(Request::Choose(what)));
        let now: jiff::Zoned =
            jiff::civil::date(2026, 12, 30).at(18, 29, 30, 0).to_zoned(jiff::tz::TimeZone::UTC).unwrap();
        assert_eq!((until("18:30", &now), until("18:29", &now)), (Some(s(30)), Some(s(86400 - 30))));
        assert_eq!(
            Request::parse("microphone mute on"),
            Ok(Request::Level(Level::Microphone, Change::Mute(Some(true))))
        );
        for bad in [
            "volume",
            "volume +",
            "volume NaN",
            "volume 1e9",
            "brightness mute",
            "hdr maybe",
            "",
            "bar up",
            "set",
            "quit now",
            "timer 25:00",
            "timer soon",
            "awake maybe",
            "media",
            "screenshot part 3s",
            "what",
        ] {
            assert!(Request::parse(bad).is_err(), "{bad}");
        }
        for (c, _) in COMMANDS {
            let word = c.split_whitespace().next().unwrap();
            let value = match word {
                "set" => " x",
                "volume" | "microphone" | "brightness" => " 50",
                "media" => " next",
                _ => "",
            };
            assert!(Request::parse(&format!("{word}{value}")).is_ok(), "{c}");
        }
    }
}

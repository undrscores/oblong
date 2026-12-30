//! `oblong COMMAND`: a word to the oblong that runs, over a socket in the runtime directory.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

use crate::controls::Level;
use crate::shell::Of;

/// Every command, for `--help`.
pub const COMMANDS: [(&str, &str); 23] = [
    ("bar [show|hide]", "have the bar on the screen always, or not (without a word: the other of the two)"),
    ("launcher", "start an application, or put the launcher away"),
    ("controls", "volume, speakers, microphone, brightness, HDR and night light, or put them away"),
    ("volume +5|-5|50|mute", "louder, softer, this much, or silent and back (in %); `mute on` and `mute off` too"),
    ("microphone +5|-5|50|mute", "the same for the microphone"),
    ("brightness +5|-5|50", "of the monitor that the pointer is on (in HDR mode: how bright white is)"),
    ("hdr [on|off]", "HDR mode on the monitor that the pointer is on"),
    ("night [on|off]", "the night light, until the schedule says something else"),
    ("notifications", "those you missed, or put them away"),
    ("dismiss", "you have seen the notifications that show"),
    ("quiet [on|off]", "do not disturb: only urgent notifications show, the others are in the list"),
    ("lock", "lock the screen; it is locked when this returns"),
    ("power", "lock, log out, restart or shut down"),
    ("tray", "programs that go on without a window, and their menus"),
    ("network", "wireless networks, cables and tunnels: connect, disconnect"),
    ("bluetooth", "devices: connect, disconnect, pair new ones"),
    ("clipboard", "what you copied: type to search, Enter copies it again"),
    ("screenshot", "... of a part or a window that you choose; or: screenshot screen, screenshot window"),
    ("canvas", "the map of the canvas, or put it away"),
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
    Notifications,
    Dismiss,
    Quiet(Option<bool>),
    Lock,
    Power,
    Tray,
    Network,
    Bluetooth,
    Clipboard,
    Screenshot(Of),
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
            ("screenshot", "") => Self::Screenshot(Of::Part),
            ("screenshot", "screen") => Self::Screenshot(Of::Screen),
            ("screenshot", "window") => Self::Screenshot(Of::Window),
            ("lock", "") => Self::Lock,
            ("canvas", "") => Self::Canvas,
            ("set", s) if !s.is_empty() => Self::Set(s.into()),
            ("reload", "") => Self::Reload,
            ("state", "") => Self::State,
            ("quit", "") => Self::Quit,
            _ => return Err(format!("there is no command `{}` (oblong --help lists them)", line.trim())),
        })
    }
}

/// One for each uwc.
fn path() -> Result<PathBuf, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(Request::parse("bar show\n"), Ok(Request::Bar(Some(true))));
        assert_eq!(Request::parse("set bar  height=4"), Ok(Request::Set("bar  height=4".into())));
        assert_eq!(Request::parse("volume +5"), Ok(Request::Level(Level::Volume, Change::By(0.05))));
        assert_eq!(Request::parse("brightness 50%"), Ok(Request::Level(Level::Brightness, Change::To(0.5))));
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
            "what",
        ] {
            assert!(Request::parse(bad).is_err(), "{bad}");
        }
        for (c, _) in COMMANDS {
            let word = c.split_whitespace().next().unwrap();
            let value = match word {
                "set" => " x",
                "volume" | "microphone" | "brightness" => " 50",
                _ => "",
            };
            assert!(Request::parse(&format!("{word}{value}")).is_ok(), "{c}");
        }
    }
}

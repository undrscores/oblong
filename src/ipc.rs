//! `oblong COMMAND`: a word to the oblong that runs, over a socket in the runtime directory.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

/// Every command, for `--help`.
pub const COMMANDS: [(&str, &str); 7] = [
    ("bar [show|hide]", "have the bar on the screen always, or not (without a word: the other of the two)"),
    ("launcher", "start an application, or put the launcher away"),
    ("canvas", "the map of the canvas, or put it away"),
    ("set 'SETTINGS'", "change settings until the config is read again: set 'bar height=40'"),
    ("reload", "read the config again (saving it does that too)"),
    ("state", "what is on the screen, as JSON"),
    ("quit", "end oblong"),
];

#[derive(PartialEq, Debug)]
pub enum Request {
    /// None: the other way around.
    Bar(Option<bool>),
    Launcher,
    Canvas,
    Set(String),
    Reload,
    State,
    Quit,
}

impl Request {
    pub fn parse(line: &str) -> Result<Self, String> {
        let (word, rest) = line.trim().split_once(char::is_whitespace).unwrap_or((line.trim(), ""));
        Ok(match (word, rest.trim()) {
            ("bar", "") => Self::Bar(None),
            ("bar", "show") => Self::Bar(Some(true)),
            ("bar", "hide") => Self::Bar(Some(false)),
            ("launcher", "") => Self::Launcher,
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
        for bad in ["", "bar up", "set", "quit now", "what"] {
            assert!(Request::parse(bad).is_err(), "{bad}");
        }
        for (c, _) in COMMANDS {
            let word = c.split_whitespace().next().unwrap();
            assert!(Request::parse(&format!("{word}{}", if word == "set" { " x" } else { "" })).is_ok(), "{c}");
        }
    }
}

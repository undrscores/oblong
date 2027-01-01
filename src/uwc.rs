//! uwc's control socket: its state after every change, and commands. Only what oblong shows is read.

use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;

use serde::{Deserialize, Serialize};

use crate::config::Rgba;

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct State {
    pub version: Option<String>,
    /// Goes up when uwc's commands or its state change; 0 in one that does not say so yet.
    pub protocol: u32,
    /// The monitor that the pointer is on.
    pub selmon: String,
    pub config_rev: u32,
    pub config_error: Option<String>,
    /// `DISPLAY` of its Xwayland.
    pub x11_display: Option<String>,
    /// (Missing in a uwc from before 30 December 2026.)
    pub mod_held: Option<bool>,
    pub monitors: Vec<Monitor>,
    pub windows: Vec<Window>,
    pub zones: Vec<Zone>,
    pub keyboard_layout: Keyboard,
    /// Programs that keep taking pictures of the screen.
    pub watched: Vec<Watcher>,
}

/// It looks at one of the two.
#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Watcher {
    pub pid: i32,
    pub monitor: Option<String>,
    pub window: Option<u32>,
}

/// A place on the canvas of a tag that has a name.
#[derive(Deserialize, Serialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Zone {
    pub name: String,
    pub tag: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Made while uwc ran, so it can be taken away; the others are in its config.
    pub saved: bool,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Monitor {
    pub name: String,
    /// What the monitor itself is called, whatever port it is at (older ones of uwc do not say).
    pub id: Option<String>,
    pub width: f32,
    pub height: f32,
    pub viewport: Viewport,
    pub tags: Vec<Tag>,
    /// When it is in HDR mode.
    pub hdr: Option<Hdr>,
    pub hdr_capable: bool,
    // (For the settings.)
    pub scale: f32,
    pub vrr: String,
    pub modes: Vec<Mode>,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    pub current: bool,
    pub preferred: bool,
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq, Debug)]
pub struct Hdr {
    /// How bright white is, in cd/m².
    pub white: f32,
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq, Debug)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Tag {
    pub n: u32,
    pub name: Option<String>,
    pub active: bool,
    pub occupied: bool,
    pub urgent: bool,
    pub bookmarks: Vec<Bookmark>,
    pub tiling: Option<Tiling>,
}

/// A view that was remembered.
#[derive(Deserialize, Default, Clone, Copy, PartialEq, Debug)]
pub struct Bookmark {
    pub n: u32,
    #[serde(flatten)]
    pub view: Viewport,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
pub struct Tiling {
    pub layout: String,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Window {
    pub id: u32,
    pub title: String,
    pub app_id: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub monitor: String,
    pub tags: u32,
    pub focused: bool,
    pub urgent: bool,
    pub minimized: bool,
    pub fullscreen: bool,
    pub pinned: bool,
    /// Not in a tiling layout.
    pub floating: bool,
    pub maximized: bool,
    pub above: bool,
    /// Part of the canvas, like a picture on a wall.
    pub widget: bool,
    /// The window that a program opened from this terminal, which is hidden meanwhile.
    pub swallowed_by: Option<u32>,
    /// It shares its frame with others.
    pub tab: Option<Tab>,
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Tab {
    pub shown: bool,
}

impl Window {
    /// Minimized, or behind another one in its frame.
    pub fn hidden(&self) -> bool {
        self.minimized || self.tab.as_ref().is_some_and(|t| !t.shown)
    }
}

#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Keyboard {
    pub name: String,
    pub count: u32,
    pub caps_lock: bool,
}

/// Of a tag, by its number.
fn bit(n: u32) -> u32 {
    1u32.checked_shl(n.saturating_sub(1)).unwrap_or(0)
}

impl Tag {
    pub fn bit(&self) -> u32 {
        bit(self.n)
    }

    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.n.to_string())
    }
}

impl Monitor {
    /// The tags it shows, as bits.
    pub fn shown(&self) -> u32 {
        self.tags.iter().filter(|t| t.active).fold(0, |all, t| all | t.bit())
    }
}

impl Window {
    /// In one line: a title can have several, or other things that do not belong in one.
    pub fn name(&self) -> String {
        let name = if self.title.is_empty() { &self.app_id } else { &self.title };
        name.replace(|c: char| c.is_control(), " ")
    }
}

impl State {
    /// What others than `mine` look at, in words, and the first window of it.
    pub fn shared(&self, mine: impl Fn(i32) -> bool) -> (String, Option<u32>) {
        let mut all: Vec<_> = self.watched.iter().filter(|w| !mine(w.pid)).map(|w| (w.window, &w.monitor)).collect();
        all.sort();
        all.dedup();
        let name = |(window, monitor): &(Option<u32>, &Option<String>)| match (window, monitor) {
            (Some(id), _) => {
                let name = self.windows.iter().find(|w| w.id == *id).map_or(t!("a window").into(), Window::name);
                if name.chars().count() > 24 {
                    name.chars().take(22).chain("...".chars()).collect()
                } else {
                    name
                }
            }
            (_, Some(name)) if self.monitors.len() > 1 => name.clone(),
            _ => t!("the screen").into(),
        };
        let names: Vec<_> = all.iter().map(name).collect();
        (names.join(", "), all.iter().find_map(|w| w.0))
    }

    /// What does not work with this uwc, because it is older than what oblong was made for.
    pub fn missing(&self) -> Option<String> {
        let mut all = Vec::new();
        if self.mod_held.is_none() {
            all.push("holding Mod does not show a hidden bar");
        }
        if self.protocol < 1 {
            all.push("the map has no zones, and HDR is forgotten when uwc's config is read again");
        }
        if self.protocol < 2 {
            all.push("uwc's options are not in the settings window");
        }
        if self.protocol < 3 {
            all.push("the bar does not say that the screen is shared");
        }
        if self.protocol < 4 {
            all.push("the list of the keys is empty");
        }
        if self.protocol < 7 {
            all.push("the settings window has no page for the keys");
        }
        if self.protocol < 8 {
            all.push("tags have no wallpapers of their own by chance");
        }
        if self.protocol < 9 {
            all.push("presets come back without bookmarks and zoom");
        }
        (!all.is_empty()).then(|| all.join("; "))
    }

    pub fn monitor(&self, name: &str) -> Option<&Monitor> {
        self.monitors.iter().find(|m| m.name == name)
    }

    /// The windows that lie on the canvas of a monitor, on any of these tags.
    pub fn windows_on<'a>(&'a self, m: &'a Monitor, tags: u32) -> impl Iterator<Item = &'a Window> {
        self.windows.iter().filter(move |w| w.monitor == m.name && w.tags & tags != 0 && !w.hidden() && !w.pinned)
    }

    pub fn zones_on(&self, tags: u32) -> impl Iterator<Item = &Zone> {
        self.zones.iter().filter(move |z| bit(z.tag) & tags != 0)
    }
}

pub enum News {
    State(Box<State>),
    Accent(Rgba),
    /// Its `background-image-mode`.
    Mode(String),
    /// Its options, to who asked for them with `describe`.
    Described(Box<crate::settings::Described>),
    /// Its keys, to who asked with `binds`.
    Binds(Box<crate::settings::Binds>),
    /// What was used on the mouse, to who asked with `pick-button`.
    Button(String),
}

/// Keys that belong together, as one line.
#[derive(Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Bind {
    /// The mode of uwc that they are in; None: they always work.
    pub mode: Option<String>,
    pub keys: String,
    pub what: String,
    pub group: String,
    pub action: String,
}

pub struct Uwc {
    pub socket: UnixStream,
    unread: Vec<u8>,
}

fn socket() -> std::io::Result<UnixStream> {
    UnixStream::connect(std::env::var_os("UWC_SOCKET").ok_or(std::io::Error::other("UWC_SOCKET is not set"))?)
}

/// Its state, once.
pub fn now() -> std::io::Result<State> {
    let mut socket = socket()?;
    socket.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    socket.write_all(b"state\n")?;
    let mut line = Vec::new();
    std::io::BufRead::read_until(&mut std::io::BufReader::new(socket), b'\n', &mut line)?;
    match news(&line) {
        Some(News::State(s)) => Ok(*s),
        _ => Err(std::io::Error::other("it gives an answer that is not understood")),
    }
}

impl Uwc {
    pub fn connect() -> std::io::Result<Self> {
        let mut socket = socket()?;
        socket.write_all(b"subscribe\nget focus-color\n")?;
        socket.set_nonblocking(true)?;
        Ok(Self { socket, unread: Vec::new() })
    }

    pub fn send(&mut self, command: &str) {
        // (Its answers are read all the time, so there is always room. Without uwc, `read` says so.)
        let _ = self.socket.write_all(format!("{command}\n").as_bytes());
    }

    /// What has arrived; `Err` when uwc is gone.
    pub fn read(&mut self) -> std::io::Result<Vec<News>> {
        let mut chunk = [0; 16384];
        loop {
            match self.socket.read(&mut chunk) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.unread.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => (),
                Err(e) => return Err(e),
            }
        }
        let Some(end) = self.unread.iter().rposition(|b| *b == b'\n') else { return Ok(Vec::new()) };
        let news = self.unread[..end].split(|b| *b == b'\n').filter_map(news).collect();
        self.unread.drain(..=end);
        Ok(news)
    }
}

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
enum Line {
    State(Box<State>),
    Option {
        name: String,
        value: serde_json::Value,
    },
    Described(Box<crate::settings::Described>),
    Binds(Box<crate::settings::Binds>),
    PickedButton {
        button: String,
    },
    /// (Answers to commands are lines too.)
    #[serde(other)]
    Other,
}

fn news(line: &[u8]) -> Option<News> {
    match serde_json::from_slice(line).ok()? {
        Line::State(s) => Some(News::State(s)),
        Line::Option { name, value } if name == "focus-color" => {
            crate::config::rgba(value.as_str()?).map(|[r, g, b, _]| News::Accent([r, g, b, 255]))
        }
        Line::Option { name, value } if name == "background-image-mode" => Some(News::Mode(value.as_str()?.into())),
        Line::Described(d) => Some(News::Described(d)),
        Line::Binds(b) => Some(News::Binds(b)),
        Line::PickedButton { button } => Some(News::Button(button)),
        _ => None,
    }
}

/// The program that is at the other end of uwc's socket.
pub fn program_of(uwc: &Uwc) -> std::path::PathBuf {
    let pid = rustix::net::sockopt::socket_peercred(&uwc.socket).map(|c| c.pid.as_raw_nonzero());
    pid.ok()
        .and_then(|p| std::fs::read_link(format!("/proc/{p}/exe")).ok())
        .filter(|p| p.exists())
        .unwrap_or("uwc".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_uwc() {
        let state = br#"{"event":"state","selmon":"A","mod_held":true,"new":1,"monitors":[{"name":"A","tags":[{"n":2,"name":null,"active":true}]}]}"#;
        let Some(News::State(s)) = news(state) else { panic!() };
        assert_eq!((s.mod_held, s.monitors[0].shown(), s.monitors[0].tags[0].label()), (Some(true), 2, "2".into()));
        let color = br##"{"event":"option","name":"focus-color","value":"#00557780"}"##;
        assert!(matches!(news(color), Some(News::Accent([0, 0x55, 0x77, 255]))));
        assert!(news(b"{\"ok\":true}").is_none() && news(b"what").is_none());
    }

    #[test]
    fn what_is_shared() {
        let of = |monitors: &str, watched: &str| {
            let windows =
                r#"[{"id":7,"title":"Mail\nand more"},{"id":8,"app_id":"a.name.that.is.far.too.long.for.it"}]"#;
            let state = format!(r#"{{"monitors":{monitors},"windows":{windows},"watched":{watched}}}"#);
            serde_json::from_str::<State>(&state).unwrap().shared(|pid| pid == 1)
        };
        let (one, two) = (r#"[{"name":"A"}]"#, r#"[{"name":"A"},{"name":"B"}]"#);
        assert_eq!(of(one, "[]"), (String::new(), None));
        assert_eq!(of(one, r#"[{"pid":1,"monitor":"A"}]"#), (String::new(), None), "its own film");
        let a = r#"{"pid":2,"monitor":"A","window":null}"#;
        assert_eq!(of(one, &format!("[{a},{a}]")), ("the screen".into(), None), "once");
        let more = format!(r#"[{{"pid":3,"window":8}},{a},{{"pid":3,"window":7}}]"#);
        assert_eq!(of(two, &more), ("A, Mail and more, a.name.that.is.far.too...".into(), Some(7)));
    }
}

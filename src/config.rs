//! `~/.config/oblong/config.kdl`: everything that can be changed. What it does not name keeps its default, and
//! `config.def.kdl` has every option with its default (a test compares the two). One for everybody who uses the computer,
//! `/etc/xdg/oblong/config.kdl`, is under yours.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::kdl::{self, Node, Val};

type R<T> = Result<T, String>;

/// Red, green, blue, alpha.
pub type Rgba = [u8; 4];

/// A color, or the name of one in `colors { }`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Color {
    Rgba(Rgba),
    Background,
    Text,
    Dim,
    Accent,
    Urgent,
    Line,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Colors {
    pub background: Rgba,
    pub text: Rgba,
    pub dim: Rgba,
    /// None: the color uwc gives the focused window.
    pub accent: Option<Rgba>,
    pub urgent: Rgba,
    pub line: Rgba,
}

impl Colors {
    pub fn get(&self, c: Color, uwc: Rgba) -> Rgba {
        match c {
            Color::Rgba(c) => c,
            Color::Background => self.background,
            Color::Text => self.text,
            Color::Dim => self.dim,
            Color::Accent => self.accent.unwrap_or(uwc),
            Color::Urgent => self.urgent,
            Color::Line => self.line,
        }
    }

    /// For text on something of this color: that of text, or the background's where that reads better. (The accent is
    /// anything: it comes from uwc's config.)
    pub fn on(&self, ground: Color, uwc: Rgba) -> Rgba {
        let ground = self.get(ground, uwc);
        let reads = |c: Rgba| contrast(c, ground);
        // (It has to be clearly better: text that is dark here and light there is restless.)
        let [r, g, b, _] = self.background;
        let other = [r, g, b, 255];
        if reads(other) > 1.2 * reads(self.text) {
            other
        } else {
            self.text
        }
    }
}

/// How well one color can be told from another: 1 not at all, 21 is black on white. (As in the guidelines for the web,
/// which want 4.5 for text and 3 for large text.)
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let light = |c: Rgba| {
        let part = |v: u8| (v as f32 / 255.0).powf(2.2);
        0.2126 * part(c[0]) + 0.7152 * part(c[1]) + 0.0722 * part(c[2]) + 0.05
    };
    (light(a) / light(b)).max(light(b) / light(a))
}

/// How one part looks, where that differs from the rest.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Look {
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub size: Option<f32>,
    pub padding: Option<f32>,
}

/// Something in the bar.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Item {
    pub look: Look,
    pub click: Option<String>,
    pub right_click: Option<String>,
    pub scroll_up: Option<String>,
    pub scroll_down: Option<String>,
    /// The clock's.
    pub format: String,
    /// The tags': also those without windows.
    pub all: bool,
    /// Of `custom`: a command whose first line it shows, and how often that is asked again.
    pub run: Option<String>,
    pub every: Option<Duration>,
    /// The battery's: from how many % on it warns.
    pub low: u32,
    /// The tray's: not the names of programs, if they have a picture.
    pub pictures: bool,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Show {
    pub always: bool,
    pub hold_mod: bool,
    pub edge: bool,
    pub tag_switch: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Bar {
    pub show: Show,
    pub hold_delay: Duration,
    pub linger: Duration,
    pub bottom: bool,
    pub height: f32,
    pub shift: f32,
    pub left: Vec<String>,
    pub center: Vec<String>,
    pub right: Vec<String>,
    pub items: BTreeMap<String, Item>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Canvas {
    pub width: f32,
    pub height: f32,
    pub titles: bool,
    pub tags: bool,
    pub timeout: Duration,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Launcher {
    pub width: f32,
    pub lines: usize,
    pub terminal: String,
    pub timeout: Duration,
    /// The file for what is written down.
    pub notes: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Controls {
    pub width: f32,
    pub timeout: Duration,
    /// Of a key, or of a wheel; 1 is 100%, as in the next.
    pub step: f32,
    pub loudest: f32,
    /// What 100% brightness is in HDR mode, in cd/m².
    pub hdr_brightest: f32,
}

/// The slider that shows for a moment after a key.
#[derive(Clone, PartialEq, Debug)]
pub struct Level {
    pub width: f32,
    pub linger: Duration,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Notifications {
    pub width: f32,
    /// At which edges of the screen: left (-1), the middle (0) or right (1), and whether at the bottom.
    pub position: (i8, bool),
    pub timeout: Duration,
    pub urgent_timeout: Duration,
    /// How many show at once, and how many are kept.
    pub most: usize,
    pub history: usize,
    /// The programs whose notifications never show, and are not counted.
    pub mute: Vec<String>,
    /// Out of pictures, films and shared screens.
    pub private: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Lock {
    /// As in `date`.
    pub clock: String,
    pub date: String,
    /// Of the clock.
    pub size: f32,
    pub screen_off: Option<Duration>,
}

/// After how long without use; None: never.
#[derive(Clone, PartialEq, Debug)]
pub struct Idle {
    pub dim: Option<Duration>,
    /// 1 is black.
    pub dim_by: f32,
    pub lock: Option<Duration>,
    pub screen_off: Option<Duration>,
    /// Also while a fullscreen window shows.
    pub fullscreen: bool,
    /// Programs that count as use while a window of theirs is on the screen.
    pub awake: Vec<String>,
    pub before_sleep: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Lists {
    pub width: f32,
    /// How many lines show at once.
    pub lines: usize,
    pub timeout: Duration,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Screenshot {
    pub folder: String,
    pub save: bool,
    pub copy: bool,
    /// What reads the text in one: "auto", or a command.
    pub text_program: String,
    /// "auto", or as tesseract calls them.
    pub text_language: String,
    /// What draws on one: "auto", "own" or a command.
    pub draw_program: String,
    /// What is drawn on one.
    pub mark_color: Color,
    pub mark_width: f32,
    pub mark_font_size: f32,
}

/// Films of the screen.
#[derive(Clone, PartialEq, Debug)]
pub struct Record {
    pub folder: String,
    /// "auto", one that oblong knows, or a command.
    pub program: String,
    /// With what the speakers play.
    pub sound: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Timer {
    pub sound: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Calendar {
    pub first_day: jiff::civil::Weekday,
    pub week_numbers: bool,
    pub timeout: Duration,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Wallpaper {
    pub folder: String,
    /// How long until another one, chosen by chance; None: never.
    pub every: Option<Duration>,
    /// Which folder in that folder; empty: all of them.
    pub set: String,
    /// The set of a tag that has one of its own.
    pub tags: BTreeMap<u32, String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Clipboard {
    /// How many things that were copied it remembers.
    pub keep: usize,
    /// Nothing that is copied in these programs.
    pub skip: Vec<String>,
}

/// What is so while a game fills the screen.
#[derive(Clone, PartialEq, Debug)]
pub struct Game {
    /// The programs that are games.
    pub auto: Vec<String>,
    pub quiet: bool,
    pub hide_bar: bool,
    pub performance: bool,
}

/// The login screen; the rest of its look is that of the lock screen.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Greeter {
    /// Who can be chosen. Empty: everybody who can log in.
    pub users: Vec<String>,
    /// What is chosen until somebody has chosen something else.
    pub session: String,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Power {
    pub width: f32,
    pub show: Vec<String>,
    /// What those of the user's own run.
    pub custom: BTreeMap<String, String>,
    pub timeout: Duration,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Night {
    /// In kelvin.
    pub temperature: u32,
    /// From when to when, in seconds of the day.
    pub schedule: Option<(u32, u32)>,
    pub fade: Duration,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub colors: Colors,
    /// "system", or one that oblong has (words.rs).
    pub language: String,
    pub font: String,
    pub font_size: f32,
    pub border: f32,
    pub padding: f32,
    pub bar: Bar,
    pub canvas: Canvas,
    pub launcher: Launcher,
    pub controls: Controls,
    pub level: Level,
    pub night: Night,
    pub notifications: Notifications,
    pub lock: Lock,
    pub idle: Idle,
    pub power: Power,
    pub greeter: Greeter,
    pub lists: Lists,
    pub screenshot: Screenshot,
    pub record: Record,
    pub clipboard: Clipboard,
    pub timer: Timer,
    pub calendar: Calendar,
    pub wallpaper: Wallpaper,
    pub game: Game,
}

/// What a bar can have without `custom`.
pub const ITEMS: [&str; 23] = [
    "tags",
    "title",
    "clock",
    "cpu",
    "memory",
    "gpu",
    "canvas",
    "zoom",
    "layout",
    "keyboard",
    "volume",
    "notifications",
    "tray",
    "network",
    "bluetooth",
    "media",
    "timer",
    "awake",
    "game",
    "recording",
    "sharing",
    "caps-lock",
    "battery",
];

const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

impl Default for Config {
    fn default() -> Self {
        let mut items: BTreeMap<_, _> = ITEMS.iter().map(|n| (n.to_string(), Item::default())).collect();
        items.get_mut("clock").unwrap().format = "%a %-d %b  %H:%M".into();
        items.get_mut("title").unwrap().look.color = Some(Color::Dim);
        items.get_mut("battery").unwrap().low = 15;
        items.get_mut("tray").unwrap().pictures = true;
        for name in crate::stats::ITEMS {
            let item = items.get_mut(name).unwrap();
            (item.every, item.look.color) = (Some(Duration::from_secs(5)), Some(Color::Dim));
        }
        let list = |names: &[&str]| names.iter().map(ToString::to_string).collect();
        Self {
            colors: Colors {
                background: [0, 0, 0, 255],
                text: [0xb8, 0xb8, 0xb8, 255],
                dim: [0x78, 0x78, 0x78, 255],
                accent: None,
                urgent: [0xcc, 0x48, 0x48, 255],
                line: [0x2c, 0x2c, 0x2c, 255],
            },
            language: "system".into(),
            font: "system".into(),
            font_size: 13.0,
            border: 1.0,
            padding: 10.0,
            bar: Bar {
                show: Show { always: true, hold_mod: true, edge: true, tag_switch: true },
                hold_delay: Duration::from_millis(200),
                linger: Duration::from_millis(1000),
                bottom: false,
                height: 28.0,
                shift: 4.0,
                left: list(&["tags", "title"]),
                center: list(&["clock"]),
                right: list(&[
                    "recording",
                    "sharing",
                    "tray",
                    "timer",
                    "awake",
                    "game",
                    "caps-lock",
                    "cpu",
                    "memory",
                    "gpu",
                    "canvas",
                    "zoom",
                    "layout",
                    "keyboard",
                    "notifications",
                    "bluetooth",
                    "network",
                    "volume",
                    "battery",
                ]),
                items,
            },
            canvas: Canvas { width: 720.0, height: 440.0, titles: true, tags: true, timeout: Duration::from_secs(10) },
            launcher: Launcher {
                width: 600.0,
                lines: 10,
                terminal: "auto".into(),
                timeout: Duration::from_secs(30),
                notes: "$DOCUMENTS/notes.txt".into(),
            },
            controls: Controls {
                width: 460.0,
                timeout: Duration::from_secs(10),
                step: 0.05,
                loudest: 1.0,
                hdr_brightest: 400.0,
            },
            level: Level { width: 360.0, linger: Duration::from_millis(1500) },
            notifications: Notifications {
                width: 400.0,
                position: (1, false),
                timeout: Duration::from_secs(6),
                urgent_timeout: Duration::from_secs(30),
                most: 4,
                history: 50,
                mute: Vec::new(),
                private: true,
            },
            lock: Lock {
                clock: "%H:%M".into(),
                date: "%A %-d %B".into(),
                size: 72.0,
                screen_off: Some(Duration::from_secs(60)),
            },
            idle: Idle {
                dim: Some(Duration::from_secs(4 * 60)),
                dim_by: 0.7,
                lock: Some(Duration::from_secs(5 * 60)),
                screen_off: Some(Duration::from_secs(6 * 60)),
                fullscreen: false,
                awake: Vec::new(),
                before_sleep: true,
            },
            lists: Lists { width: 360.0, lines: 16, timeout: Duration::from_secs(30) },
            screenshot: Screenshot {
                folder: "$PICTURES/Screenshots".into(),
                save: true,
                copy: true,
                text_program: "auto".into(),
                text_language: "auto".into(),
                draw_program: "auto".into(),
                mark_color: Color::Urgent,
                mark_width: 3.0,
                mark_font_size: 20.0,
            },
            record: Record { folder: "$VIDEOS/Recordings".into(), program: "auto".into(), sound: true },
            timer: Timer { sound: true },
            calendar: Calendar {
                first_day: jiff::civil::Weekday::Monday,
                week_numbers: true,
                timeout: Duration::from_secs(30),
            },
            clipboard: Clipboard {
                keep: 100,
                skip: list(&["keepassxc", "bitwarden", "1password", "proton-pass", "enpass"]),
            },
            game: Game {
                auto: list(&["steam_app_*", "*.exe", "gamescope", "minecraft*"]),
                quiet: true,
                hide_bar: true,
                performance: true,
            },
            wallpaper: Wallpaper {
                folder: "$PICTURES/Wallpapers".into(),
                every: None,
                set: String::new(),
                tags: BTreeMap::new(),
            },
            greeter: Greeter { users: Vec::new(), session: "uwc".into() },
            power: Power {
                width: 200.0,
                show: list(&["lock", "log-out", "restart", "shut-down"]),
                custom: BTreeMap::new(),
                timeout: Duration::from_secs(10),
            },
            night: Night { temperature: 3500, schedule: None, fade: Duration::from_secs(1800) },
        }
    }
}

/// One setting, written as `name value` in a block or as `name=value` behind the node's name.
struct Setting<'a> {
    name: &'a str,
    values: Vec<&'a Val>,
    line: usize,
}

fn settings(n: &Node) -> R<Vec<Setting<'_>>> {
    let mut all: Vec<_> = n.props.iter().map(|(name, v)| Setting { name, values: vec![v], line: n.line }).collect();
    for k in &n.kids {
        if !k.props.is_empty() || !k.kids.is_empty() {
            return Err(format!("line {}: `{}` takes only values", k.line, k.name));
        }
        all.push(Setting { name: &k.name, values: k.args.iter().collect(), line: k.line });
    }
    Ok(all)
}

impl Setting<'_> {
    fn wants<T>(&self, what: &str) -> R<T> {
        Err(format!("line {}: `{}` is {what}", self.line, self.name))
    }

    fn unknown<T>(&self, of: &str) -> R<T> {
        Err(format!("line {}: `{of}` has no option `{}`", self.line, self.name))
    }

    fn one(&self) -> Option<&Val> {
        if let [v] = self.values[..] {
            Some(v)
        } else {
            None
        }
    }

    fn number(&self, min: f64, max: f64) -> R<f32> {
        match self.one().and_then(Val::as_num) {
            Some(n) if (min..=max).contains(&n) => Ok(n as f32),
            _ => self.wants(&format!("a number from {min} to {max}")),
        }
    }

    /// `true` may be left out.
    fn flag(&self) -> R<bool> {
        match self.values[..] {
            [] => Ok(true),
            [Val::Bool(b)] => Ok(*b),
            _ => self.wants("true or false"),
        }
    }

    fn text(&self) -> R<String> {
        self.one().and_then(Val::as_str).map_or_else(|| self.wants("a text"), |s| Ok(s.into()))
    }

    fn list(&self) -> R<Vec<String>> {
        let all: Option<Vec<_>> = self.values.iter().map(|v| v.as_str().map(String::from)).collect();
        all.map_or_else(|| self.wants("a list of names"), Ok)
    }

    fn time(&self) -> R<Duration> {
        self.one()
            .and_then(Val::as_str)
            .and_then(time)
            .map_or_else(|| self.wants("a time, like \"200ms\", \"5s\" or \"2m\""), Ok)
    }

    /// How long without use, or "never".
    fn after(&self) -> R<Option<Duration>> {
        match self.one().and_then(Val::as_str) {
            Some("never") => Ok(None),
            // (Less would not let anybody turn it off again.)
            Some(s) => match time(s).filter(|t| *t >= Duration::from_secs(1)) {
                Some(t) => Ok(Some(t)),
                None => self.wants("a time of a second or more, like \"5m\", or \"never\""),
            },
            None => self.wants("a time, like \"5m\", or \"never\""),
        }
    }

    fn corner(&self) -> R<(i8, bool)> {
        let all = ["top-left", "top", "top-right", "bottom-left", "bottom", "bottom-right"];
        match all.iter().position(|c| Some(*c) == self.one().and_then(Val::as_str)) {
            Some(i) => Ok(((i % 3) as i8 - 1, i > 2)),
            None => self.wants(&format!("one of {}", all.join(", "))),
        }
    }

    /// "21:00" "7:00", or "never".
    fn schedule(&self) -> R<Option<(u32, u32)>> {
        let clock = |s: &str| {
            let (h, m) = s.split_once(':')?;
            let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
            (h < 24 && m < 60).then_some((h * 60 + m) * 60)
        };
        let words = self.list().unwrap_or_default();
        let times: Vec<_> = words.iter().filter_map(|w| clock(w)).collect();
        match (&words[..], &times[..]) {
            ([never], _) if never == "never" => Ok(None),
            ([_, _], [from, to]) if from != to => Ok(Some((*from, *to))),
            _ => self.wants("\"never\", or from when to when, like \"21:00\" \"7:00\""),
        }
    }

    fn rgba(&self) -> R<Rgba> {
        self.one().and_then(Val::as_str).and_then(rgba).map_or_else(|| self.wants("a color, like \"#88aaff\""), Ok)
    }

    fn color(&self) -> R<Color> {
        Ok(match self.one().and_then(Val::as_str) {
            Some("background") => Color::Background,
            Some("text") => Color::Text,
            Some("dim") => Color::Dim,
            Some("accent") => Color::Accent,
            Some("urgent") => Color::Urgent,
            Some("line") => Color::Line,
            Some(s) if rgba(s).is_some() => Color::Rgba(rgba(s).unwrap()),
            _ => return self.wants("a color, like \"#88aaff\", or text, dim, accent, urgent, line or background"),
        })
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub fn rgba(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#').filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let hex = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect::<String>() + "ff",
        6 => hex.to_owned() + "ff",
        8 => hex.to_owned(),
        _ => return None,
    };
    u32::from_str_radix(&hex, 16).ok().map(u32::to_be_bytes)
}

pub fn time(s: &str) -> Option<Duration> {
    let unit = s.find(|c: char| c.is_ascii_alphabetic())?;
    let factor = match &s[unit..] {
        "ms" => 0.001,
        "s" => 1.0,
        "m" => 60.0,
        "h" => 3600.0,
        _ => return None,
    };
    let n = s[..unit].trim().parse::<f64>().ok()? * factor;
    (0.0..=86400.0).contains(&n).then(|| Duration::from_secs_f64(n))
}

impl Item {
    fn set(&mut self, name: &str, custom: bool, s: &Setting) -> R<()> {
        match s.name {
            "color" => self.look.color = Some(s.color()?),
            "background" => self.look.background = Some(s.color()?),
            "size" => self.look.size = Some(s.number(4.0, 200.0)?),
            "padding" => self.look.padding = Some(s.number(0.0, 200.0)?),
            "click" => self.click = Some(s.text()?),
            "right-click" => self.right_click = Some(s.text()?),
            "scroll-up" => self.scroll_up = Some(s.text()?),
            "scroll-down" => self.scroll_down = Some(s.text()?),
            "format" if name == "clock" => {
                self.format = s.text()?;
                if let Err(e) = crate::bar::time(&self.format) {
                    return s.wants(&format!("no format for a time: {e}"));
                }
            }
            "low" if name == "battery" => self.low = s.number(0.0, 100.0)? as u32,
            "pictures" if name == "tray" => self.pictures = s.flag()?,
            "show" if name == "tags" => {
                self.all = match s.text()?.as_str() {
                    "used" => false,
                    "all" => true,
                    _ => return s.wants("\"used\" or \"all\""),
                }
            }
            "run" if custom => self.run = Some(s.text()?),
            "every" if custom || crate::stats::ITEMS.contains(&name) => {
                self.every = Some(s.time()?.max(Duration::from_millis(100)));
            }
            _ => return s.unknown(name),
        }
        Ok(())
    }
}

impl Config {
    /// These settings on top of the ones there are. The error says in which line it is; nothing is changed then.
    pub fn with(&self, text: &str) -> R<Self> {
        let mut c = self.clone();
        for n in &kdl::parse(text)? {
            c.node(n)?;
        }
        for name in c.bar.left.iter().chain(&c.bar.center).chain(&c.bar.right) {
            if !c.bar.items.contains_key(name) {
                return Err(format!(
                    "the bar has nothing called `{name}`: there are {}, and your own with `custom \"{name}\" {{ run \"...\"; }}`",
                    ITEMS.join(", ")
                ));
            }
        }
        let known = |n: &String| c.power.custom.contains_key(n) || crate::power::ITEMS.iter().any(|i| i.0 == n);
        if let Some(n) = c.power.show.iter().find(|n| !known(n)) {
            let all = crate::power::ITEMS.map(|i| i.0).join(", ");
            return Err(format!(
                "the power menu has nothing called `{n}`: there are {all}, and your own with `custom \"{n}\" {{ run \"...\"; }}`"
            ));
        }
        if c.power.show.is_empty() {
            return Err("the power menu has nothing in it".into());
        }
        Ok(c)
    }

    fn node(&mut self, n: &Node) -> R<()> {
        let only = |max: usize| match n.args.len() > max {
            true => Err(format!("line {}: `{}` has a value too many", n.line, n.name)),
            false => Ok(()),
        };
        // These are settings themselves: `border 1`.
        let own = Setting { name: &n.name, values: n.args.iter().collect(), line: n.line };
        match n.name.as_str() {
            "colors" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "background" => self.colors.background = s.rgba()?,
                        "text" => self.colors.text = s.rgba()?,
                        "dim" => self.colors.dim = s.rgba()?,
                        "accent" if s.one().and_then(Val::as_str) == Some("uwc") => self.colors.accent = None,
                        "accent" => self.colors.accent = Some(s.rgba()?),
                        "urgent" => self.colors.urgent = s.rgba()?,
                        "line" => self.colors.line = s.rgba()?,
                        _ => return s.unknown("colors"),
                    }
                }
            }
            "font" => {
                if !n.args.is_empty() {
                    self.font = own.text()?;
                }
                for s in settings(n)? {
                    match s.name {
                        "size" => self.font_size = s.number(4.0, 200.0)?,
                        _ => return s.unknown("font"),
                    }
                }
            }
            "language" => {
                let name = own.text()?;
                if !crate::words::LANGUAGES.contains(&name.as_str()) {
                    return own.wants(&format!("one of {}", crate::words::LANGUAGES.join(", ")));
                }
                self.language = name;
            }
            "border" => self.border = own.number(0.0, 50.0)?,
            "padding" => self.padding = own.number(0.0, 200.0)?,
            "bar" => {
                only(0)?;
                self.bar.node(n)?;
            }
            "canvas" => {
                only(0)?;
                let c = &mut self.canvas;
                for s in settings(n)? {
                    match s.name {
                        "width" => c.width = s.number(100.0, 10000.0)?,
                        "height" => c.height = s.number(100.0, 10000.0)?,
                        "titles" => c.titles = s.flag()?,
                        "tags" => c.tags = s.flag()?,
                        "timeout" => c.timeout = s.time()?,
                        _ => return s.unknown("canvas"),
                    }
                }
            }
            "launcher" => {
                only(0)?;
                let l = &mut self.launcher;
                for s in settings(n)? {
                    match s.name {
                        "width" => l.width = s.number(100.0, 10000.0)?,
                        "lines" => l.lines = s.number(1.0, 100.0)? as usize,
                        "terminal" => l.terminal = s.text()?,
                        "timeout" => l.timeout = s.time()?,
                        "notes" => l.notes = s.text()?,
                        _ => return s.unknown("launcher"),
                    }
                }
            }
            "controls" => {
                only(0)?;
                let c = &mut self.controls;
                for s in settings(n)? {
                    match s.name {
                        "width" => c.width = s.number(200.0, 10000.0)?,
                        "timeout" => c.timeout = s.time()?,
                        "step" => c.step = s.number(1.0, 100.0)? / 100.0,
                        "loudest" => c.loudest = s.number(10.0, 200.0)? / 100.0,
                        "hdr-brightest" => c.hdr_brightest = s.number(80.0, 10000.0)?,
                        _ => return s.unknown("controls"),
                    }
                }
            }
            "level" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "width" => self.level.width = s.number(200.0, 10000.0)?,
                        "linger" => self.level.linger = s.time()?,
                        _ => return s.unknown("level"),
                    }
                }
            }
            "notifications" => {
                only(0)?;
                let c = &mut self.notifications;
                for s in settings(n)? {
                    match s.name {
                        "width" => c.width = s.number(200.0, 10000.0)?,
                        "position" => c.position = s.corner()?,
                        "timeout" => c.timeout = s.time()?,
                        "urgent-timeout" => c.urgent_timeout = s.time()?,
                        "most" => c.most = s.number(1.0, 50.0)? as usize,
                        "history" => c.history = s.number(1.0, 1000.0)? as usize,
                        "mute" => c.mute = s.list()?,
                        "private" => c.private = s.flag()?,
                        _ => return s.unknown("notifications"),
                    }
                }
            }
            "lock" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "clock" => self.lock.clock = s.text()?,
                        "date" => self.lock.date = s.text()?,
                        "size" => self.lock.size = s.number(8.0, 500.0)?,
                        "screen-off" => self.lock.screen_off = s.after()?,
                        _ => return s.unknown("lock"),
                    }
                }
            }
            "idle" => {
                only(0)?;
                let c = &mut self.idle;
                for s in settings(n)? {
                    match s.name {
                        "dim" => c.dim = s.after()?,
                        "dim-by" => c.dim_by = s.number(0.0, 100.0)? / 100.0,
                        "lock" => c.lock = s.after()?,
                        "screen-off" => c.screen_off = s.after()?,
                        "fullscreen" => c.fullscreen = s.flag()?,
                        "awake" => c.awake = s.list()?,
                        "lock-before-sleep" => c.before_sleep = s.flag()?,
                        _ => return s.unknown("idle"),
                    }
                }
            }
            "lists" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "width" => self.lists.width = s.number(100.0, 2000.0)?,
                        "lines" => self.lists.lines = s.number(1.0, 200.0)? as usize,
                        "timeout" => self.lists.timeout = s.time()?,
                        _ => return s.unknown("lists"),
                    }
                }
            }
            "screenshot" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "folder" => self.screenshot.folder = s.text()?,
                        "save" => self.screenshot.save = s.flag()?,
                        "copy" => self.screenshot.copy = s.flag()?,
                        "text-program" => self.screenshot.text_program = s.text()?,
                        "text-language" => self.screenshot.text_language = s.text()?,
                        "draw-program" => self.screenshot.draw_program = s.text()?,
                        "mark-color" => self.screenshot.mark_color = s.color()?,
                        "mark-width" => self.screenshot.mark_width = s.number(1.0, 100.0)?,
                        "mark-font-size" => self.screenshot.mark_font_size = s.number(4.0, 200.0)?,
                        _ => return s.unknown("screenshot"),
                    }
                }
            }
            "record" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "folder" => self.record.folder = s.text()?,
                        "program" => self.record.program = s.text()?,
                        "sound" => self.record.sound = s.flag()?,
                        _ => return s.unknown("record"),
                    }
                }
            }
            "timer" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "sound" => self.timer.sound = s.flag()?,
                        _ => return s.unknown("timer"),
                    }
                }
            }
            "calendar" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "first-day" => {
                            let i = DAYS.iter().position(|d| Some(*d) == s.one().and_then(Val::as_str));
                            let day = i.and_then(|i| jiff::civil::Weekday::from_monday_zero_offset(i as i8).ok());
                            self.calendar.first_day =
                                day.map_or_else(|| s.wants(&format!("one of {}", DAYS.join(", "))), Ok)?;
                        }
                        "week-numbers" => self.calendar.week_numbers = s.flag()?,
                        "timeout" => self.calendar.timeout = s.time()?,
                        _ => return s.unknown("calendar"),
                    }
                }
            }
            "wallpaper" => {
                only(0)?;
                let mut own = n.clone();
                for k in n.kids.iter().filter(|k| k.name == "tag") {
                    let wants =
                        || format!("line {}: write `tag 1 {{ set \"Nature\"; }}`, with a tag from 1 to 9", k.line);
                    let tag = match &k.args[..] {
                        [v] => v.as_num().filter(|n| (1.0..=9.0).contains(n) && n.fract() == 0.0).ok_or_else(wants)?,
                        _ => return Err(wants()),
                    };
                    match &settings(k)?[..] {
                        [s] if s.name == "set" => drop(self.wallpaper.tags.insert(tag as u32, s.text()?)),
                        _ => return Err(wants()),
                    }
                }
                own.kids.retain(|k| k.name != "tag");
                for s in settings(&own)? {
                    match s.name {
                        "folder" => self.wallpaper.folder = s.text()?,
                        "every" => self.wallpaper.every = s.after()?,
                        "set" => self.wallpaper.set = s.text()?,
                        _ => return s.unknown("wallpaper"),
                    }
                }
            }
            "game" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "auto" => self.game.auto = s.list()?,
                        "quiet" => self.game.quiet = s.flag()?,
                        "hide-bar" => self.game.hide_bar = s.flag()?,
                        "performance" => self.game.performance = s.flag()?,
                        _ => return s.unknown("game"),
                    }
                }
            }
            "clipboard" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "keep" => self.clipboard.keep = s.number(0.0, 10000.0)? as usize,
                        "skip" => self.clipboard.skip = s.list()?,
                        _ => return s.unknown("clipboard"),
                    }
                }
            }
            "greeter" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "users" => {
                            self.greeter.users = s.list()?;
                            self.greeter.users.retain(|u| u != "auto");
                        }
                        "session" => self.greeter.session = s.text()?,
                        _ => return s.unknown("greeter"),
                    }
                }
            }
            "power" => {
                only(0)?;
                let mut own = n.clone();
                for k in &n.kids {
                    if k.name == "custom" {
                        let wants = || format!("line {}: write `custom \"Name\" {{ run \"command\"; }}`", k.line);
                        let name = k.arg_str(0).ok_or_else(wants)?.to_string();
                        match &settings(k)?[..] {
                            [s] if s.name == "run" => drop(self.power.custom.insert(name, s.text()?)),
                            _ => return Err(wants()),
                        }
                    }
                }
                own.kids.retain(|k| k.name != "custom");
                for s in settings(&own)? {
                    match s.name {
                        "width" => self.power.width = s.number(50.0, 2000.0)?,
                        "show" => self.power.show = s.list()?,
                        "timeout" => self.power.timeout = s.time()?,
                        _ => return s.unknown("power"),
                    }
                }
            }
            "night" => {
                only(0)?;
                for s in settings(n)? {
                    match s.name {
                        "temperature" => self.night.temperature = s.number(1000.0, 6400.0)? as u32,
                        "schedule" => self.night.schedule = s.schedule()?,
                        "fade" => self.night.fade = s.time()?,
                        _ => return s.unknown("night"),
                    }
                }
            }
            _ => return Err(format!("line {}: there is no `{}`", n.line, n.name)),
        }
        Ok(())
    }
}

impl Bar {
    fn node(&mut self, n: &Node) -> R<()> {
        // The blocks of items first: what is left are the bar's own settings.
        let mut own = n.clone();
        own.kids.clear();
        for k in &n.kids {
            let custom = k.name == "custom";
            let name = if custom {
                k.arg_str(0).ok_or(format!("line {}: `custom` needs a name: custom \"gpu\" {{ ... }}", k.line))?
            } else {
                &k.name
            };
            // (One of your own with the name of what is read about the computer takes its place: it was there first.)
            if custom && ITEMS.contains(&name) && !crate::stats::ITEMS.contains(&name) {
                return Err(format!("line {}: `{name}` is there already: write `{name} {{ ... }}`", k.line));
            }
            if !custom && !ITEMS.contains(&name) {
                own.kids.push(k.clone());
                continue;
            }
            if k.args.len() > usize::from(custom) {
                return Err(format!("line {}: `{name}` has a value too many", k.line));
            }
            let item = self.items.entry(name.into()).or_default();
            // (What it was before is not for one of your own: that runs once unless it says `every`.)
            if custom && item.run.is_none() && crate::stats::ITEMS.contains(&name) {
                *item = Item::default();
            }
            for s in settings(k)? {
                item.set(name, custom, &s)?;
            }
            if custom && item.run.is_none() {
                return Err(format!("line {}: `custom \"{name}\"` needs a command: run \"...\"", k.line));
            }
        }
        for s in settings(&own)? {
            match s.name {
                "show" => {
                    self.show = Show::default();
                    for w in s.list()? {
                        match w.as_str() {
                            "always" => self.show.always = true,
                            "hold-mod" => self.show.hold_mod = true,
                            "edge" => self.show.edge = true,
                            "tag-switch" => self.show.tag_switch = true,
                            _ => return s.wants("any of \"hold-mod\", \"edge\", \"tag-switch\" and \"always\""),
                        }
                    }
                }
                "hold-delay" => self.hold_delay = s.time()?,
                "linger" => self.linger = s.time()?,
                "position" => {
                    self.bottom = match s.text()?.as_str() {
                        "top" => false,
                        "bottom" => true,
                        _ => return s.wants("\"top\" or \"bottom\""),
                    }
                }
                "height" => self.height = s.number(8.0, 400.0)?.round(),
                "shift" => self.shift = s.number(0.0, 100.0)?,
                "left" => self.left = s.list()?,
                "center" => self.center = s.list()?,
                "right" => self.right = s.list()?,
                _ => return s.unknown("bar"),
            }
        }
        Ok(())
    }
}

pub fn path() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = set("XDG_CONFIG_HOME").or_else(|| Some(set("HOME")?.join(".config")))?;
    Some(dir.join("oblong/config.kdl"))
}

/// The file that is under this one: only under yours and that of the login screen, not under one that was asked for.
pub fn system(file: &Path) -> Option<PathBuf> {
    if file != Path::new(crate::greet::CONFIG) && path().as_deref() != Some(file) {
        return None;
    }
    let dirs = std::env::var("XDG_CONFIG_DIRS").unwrap_or_default();
    let dirs = dirs.split(':').filter(|d| d.starts_with('/')).chain(["/etc/xdg"]);
    let mut all = dirs.map(|d| Path::new(d).join("oblong/config.kdl")).peekable();
    let first = all.peek().cloned(); // (Where it would be, if there is none yet.)
    all.find(|f| f.exists()).or(first)
}

/// What is under this file: the defaults, with what the system says.
pub fn under(file: Option<&Path>) -> R<Config> {
    let system = file.and_then(system);
    let text = system.as_ref().map_or(Ok(None), |f| read_text(f))?;
    let named = |e| format!("{}, {e}", system.unwrap_or_default().display());
    text.map_or(Ok(Config::default()), |t| Config::default().with(&t).map_err(named))
}

/// Everything together, with the changes that are in a file of our own (files.rs). A file that is not there is as good as an empty one.
pub fn read(file: Option<&Path>) -> R<Config> {
    let Some(file) = file else { return under(None) };
    crate::files::over(&over(&under(Some(file))?, file)?, file)
}

/// What a file says, on top of this.
pub fn over(under: &Config, file: &Path) -> R<Config> {
    let named = |e| format!("{}, {e}", file.file_name().unwrap_or_default().to_string_lossy());
    read_text(file)?.map_or(Ok(under.clone()), |t| under.with(&t).map_err(named))
}

pub fn read_text(file: &Path) -> R<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../config.def.kdl");

    #[test]
    fn the_example_is_the_defaults() {
        assert_eq!(Config::default().with(EXAMPLE).unwrap(), Config::default());
    }

    /// Every option is in the example: those that `with` knows are the match arms of this file.
    #[test]
    fn the_example_has_every_option() {
        let source = include_str!("config.rs").split("#[cfg(test)]").next().unwrap();
        for line in source.lines().map(str::trim).filter(|l| l.starts_with('"') && l.contains("=>")) {
            let name = line[1..].split('"').next().unwrap();
            if !["ms", "s", "m", "h"].contains(&name) {
                assert!(EXAMPLE.contains(name), "{name} is not in config.def.kdl");
            }
        }
    }

    #[test]
    fn a_setting_is_written_either_way() {
        let c = Config::default();
        assert_eq!(c.with("bar height=40").unwrap(), c.with("bar {\n height 40\n}").unwrap());
        assert_eq!(
            c.with("bar { clock color=\"accent\"; }").unwrap().bar.items["clock"].look.color,
            Some(Color::Accent)
        );
        assert_eq!(c.with("font size=20").unwrap().font, "system");
    }

    #[test]
    fn your_own_items() {
        let c = Config::default()
            .with(r##"bar { right "gpu"; custom "gpu" { run "x"; every "5s"; color "#8af" } }"##)
            .unwrap();
        let gpu = &c.bar.items["gpu"];
        assert_eq!(gpu.every, Some(Duration::from_secs(5)));
        assert_eq!(gpu.look.color, Some(Color::Rgba([0x88, 0xaa, 0xff, 255])));
        // More about it later, without its command.
        assert_eq!(c.with(r#"bar { custom "gpu" size=20; }"#).unwrap().bar.items["gpu"].look.size, Some(20.0));
    }

    #[test]
    fn the_colors_it_comes_with_can_be_read() {
        let c = Config::default().colors;
        assert!((contrast([0; 4], [255; 4]) - 21.0).abs() < 0.01);
        for (what, color) in [("text", c.text), ("dim", c.dim), ("urgent", c.urgent)] {
            assert!(contrast(color, c.background) >= 4.5, "{what}: {}", contrast(color, c.background));
        }
        // On what is chosen or urgent.
        let uwc = [0, 0x55, 0x77, 255];
        for ground in [Color::Accent, Color::Urgent] {
            assert!(contrast(c.on(ground, uwc), c.get(ground, uwc)) >= 3.9, "{ground:?}");
        }
    }

    #[test]
    fn text_can_be_read_on_any_accent() {
        let on = |text: &str, uwc| Config::default().with(text).unwrap().colors.on(Color::Accent, uwc);
        let (text, black) = ([0xb8, 0xb8, 0xb8, 255], [0, 0, 0, 255]);
        assert_eq!(on("", [0, 0x55, 0x77, 255]), text, "uwc's own");
        assert_eq!(on("", [0x7a, 0xa2, 0xf7, 255]), black);
        assert_eq!(on("colors { accent \"#ff8800\"; }", text), black);
        let light = "colors { background \"#f0f0f0c0\"; text \"#202020\"; accent \"#005577\"; }";
        assert_eq!(on(light, text), [0xf0, 0xf0, 0xf0, 255], "and not see-through as what it is of");
    }

    #[test]
    fn mistakes_say_where_they_are() {
        for (text, want) in [
            ("\nbar { heigth 3; }", "line 2: `bar` has no option `heigth`"),
            ("bar { height \"x\"; }", "`height` is a number from 8 to 400"),
            ("bar { left \"tgas\"; }", "nothing called `tgas`"),
            ("bar { custom \"a\" { every \"1s\"; } }", "needs a command"),
            ("bar { custom \"clock\" { run \"x\"; } }", "is there already"),
            ("bar { clock { format \"%Q%\"; } }", "no format for a time"),
            ("bar { title { format \"x\"; } }", "`title` has no option `format`"),
            ("bar { show \"never\"; }", "any of"),
            ("colors { accent \"blue\"; }", "a color, like"),
            ("canvas { timeout 5; }", "a time, like"),
            ("border 1 2", "a number"),
            ("dock { }", "there is no `dock`"),
        ] {
            let e = Config::default().with(text).unwrap_err();
            assert!(e.contains(want), "{text} -> {e}");
        }
    }
}

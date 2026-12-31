//! What can be set, in oblong and in uwc, and how it is now. Nothing here is a list by hand that could be out of date:
//! oblong's settings come from its documented config, and what they can be from the reader of that; uwc tells about its
//! own (`uwc msg describe`). Only where they are in the window is written here, and monitors and input devices.

use std::path::PathBuf;

use serde::Deserialize;

use super::binds::Bind;
use crate::config::Config;
use crate::edit::{self, way, Way};
use crate::kdl;
use crate::uwc::Monitor;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum App {
    Oblong,
    Uwc,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Kind {
    Flag,
    Number {
        min: f64,
        max: f64,
        step: f64,
    },
    /// Like "5m"; whether "never" is one too.
    Time {
        never: bool,
    },
    /// One of these. (As they are written in the file.)
    Words(Vec<String>),
    Color,
    Text,
    /// Several values.
    List,
    /// A key of uwc: it is pressed, not typed.
    Key(Box<Bind>),
    /// What a new one runs.
    Command,
}

/// One setting. Values are as they are written in the file: `28`, `"top"`, `"tags" "title"`.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub app: App,
    pub way: Way,
    pub page: usize,
    /// The heading that it is under.
    pub group: String,
    pub name: String,
    pub kind: Kind,
    pub value: String,
    pub default: String,
    /// What the config says next to it, and above it.
    pub about: String,
    pub more: String,
}

impl Item {
    /// How a value of it shows: without the quotes.
    pub fn show(&self, value: &str) -> String {
        if matches!(self.kind, Kind::Key(_)) {
            return value.into();
        }
        let (shown, name) = (plain(value), self.way.last().map_or("", |s| &s.name));
        let words: Vec<_> = shown.split_whitespace().collect();
        match (name, &words[..]) {
            ("mode", [w, h, hz]) => format!("{w} x {h}, {hz} Hz"),
            (n, [ms]) if n.ends_with("-ms") => format!("{ms} ms"),
            _ => shown,
        }
    }

    pub fn shown(&self) -> String {
        self.show(&self.value)
    }

    pub fn changed(&self) -> bool {
        self.value != self.default
    }
}

/// As it would be in the config, for whoever wants to write it there.
pub fn line(way: &[edit::Step], value: &str) -> String {
    let mut line = String::new();
    for (i, s) in way.iter().enumerate() {
        line += &s.name;
        if let Some(of) = &s.of {
            line += &format!(" {}", edit::quoted(of));
        }
        line += if i + 1 < way.len() { " { " } else { " " };
    }
    let end = if way.len() > 1 { "; }".to_string() + &" }".repeat(way.len() - 2) } else { String::new() };
    format!("{}{end}", (line + value).trim_end())
}

impl Kind {
    /// What somebody typed, as it is written in the file.
    pub fn read(&self, typed: &str) -> Result<String, String> {
        let typed = typed.trim();
        match self {
            Self::Number { min, max, .. } => match typed.replace(',', ".").parse::<f64>() {
                Ok(n) if (*min..=*max).contains(&n) => Ok(n.to_string()),
                _ => Err(t!("a number from {} to {}", min, max)),
            },
            Self::Color => {
                let hex = matches!(typed.len(), 3 | 6 | 8) && typed.chars().all(|c| c.is_ascii_hexdigit());
                Ok(edit::quoted(&format!("{}{typed}", if hex { "#" } else { "" })))
            }
            Self::List if typed.contains('"') => kdl::parse(&format!("x {typed}"))
                .map(|_| typed.to_string())
                .map_err(|_| t!("a quote is missing").into()),
            Self::List => {
                let word = |w: &str| if w.parse::<f64>().is_ok() { w.into() } else { edit::quoted(w) };
                Ok(typed.split([' ', ',']).filter(|w| !w.is_empty()).map(word).collect::<Vec<_>>().join(" "))
            }
            _ => Ok(edit::quoted(typed)),
        }
    }
}

/// Values without quotes where they need none, to type in.
pub fn bare(value: &str) -> String {
    let words = plain(value);
    let same = Kind::List.read(&words).is_ok_and(|v| v == value);
    if same {
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        value.into()
    }
}

/// A time after an arrow key: "5m" becomes "6m", and before "1m" there is "never" if that is one.
pub fn longer(time: &str, by: f64, never: bool) -> Option<String> {
    let least = if never { 1.0 } else { 0.0 };
    if time == "never" {
        return (by > 0.0).then(|| "1m".into());
    }
    let unit = time.find(|c: char| c.is_ascii_alphabetic())?;
    let step = if &time[unit..] == "ms" { 50.0 } else { 1.0 };
    let n = (time[..unit].trim().parse::<f64>().ok()? / step + by).round() * step;
    Some(if n < least && never { "never".into() } else { format!("{}{}", n.max(least), &time[unit..]) })
}

pub fn plain(value: &str) -> String {
    let nodes = kdl::parse(&format!("x {value}")).unwrap_or_default();
    let Some(n) = nodes.first() else { return value.into() };
    let one = |v: &kdl::Val| match v {
        kdl::Val::Str(s) => s.clone(),
        kdl::Val::Num(n) => n.to_string(),
        kdl::Val::Bool(b) => b.to_string(),
        kdl::Val::Null => "null".into(),
    };
    n.args.iter().map(one).collect::<Vec<_>>().join("  ")
}

pub const PAGES: [&str; 10] =
    ["Monitors", "Keyboard, mouse", "Look", "Bar", "Canvas", "Windows", "Motion", "Panels", "Lock and night", "Keys"];

/// Where uwc's options are: page, heading, and their names or how those begin (with a `*`). The first that fits counts.
const UWC: [(usize, &str, &[&str]); 18] = [
    (
        2,
        "Borders and corners of windows",
        &["border-*", "corner-radius", "root-color", "focus-color", "focus-gradient"],
    ),
    (2, "Windows that want attention", &["urgent-*"]),
    (2, "Shadows", &["shadow-*", "focus-shadow-*"]),
    (2, "Light and blur", &["opacity", "inactive-*", "*blur*", "backdrop-color", "menu-*", "fullscreen-bg"]),
    (2, "Pointer", &["cursor-*", "hardware-cursor", "warp-cursor"]),
    (4, "Background", &["background-*"]),
    (
        4,
        "Moving over the canvas",
        &["pan-*", "zoom", "zoom-*", "swipe-*", "edge-pan-*", "view-history-ms", "fit-*", "hot-zone-*"],
    ),
    (4, "Marks and names on it", &["offscreen-*", "title-*", "zone-*", "hint-*"]),
    (6, "How long things take", &["*-ms", "open-scale", "bounce", "layer-ms"]),
    (5, "Focus", &["mod-key", "sloppy-focus", "focus-in-view", "focus-on-activation", "per-window-layout"]),
    (5, "New windows", &["new-window-*", "session-restore"]),
    (5, "Moving and snapping", &["snap-*", "move-step", "group-gap", "maximize-gap"]),
    (5, "Tiling", &["tile-*"]),
    (5, "Tabs: windows in one frame", &["tab-*"]),
    (5, "Alt+Tab", &["switcher-*"]),
    (5, "Messages on the screen", &["message-scale", "show-*"]),
    (
        5,
        "For every window (a rule does it for some)",
        &["tearing", "swallow", "windowed-fullscreen", "inhibit-idle", "hide-from-*"],
    ),
    (
        0,
        "Video card",
        &["direct-scanout", "render-device", "explicit-sync", "capture-dmabuf", "wake-on-input", "xwayland"],
    ),
];

/// The same for oblong's blocks.
const OBLONG: [(usize, &str, &str); 23] = [
    (2, "language", "Text and lines of oblong"),
    (2, "colors", "Colors of oblong"),
    (2, "font", "Text and lines of oblong"),
    (2, "border", "Text and lines of oblong"),
    (2, "padding", "Text and lines of oblong"),
    (3, "bar", "Bar"),
    (4, "canvas", "The map"),
    (7, "launcher", "Launcher"),
    (7, "controls", "Controls"),
    (7, "level", "The slider after a key"),
    (7, "notifications", "Notifications"),
    (7, "lists", "Lists: tray, networks, Bluetooth"),
    (7, "screenshot", "Screenshots"),
    (7, "record", "Films of the screen"),
    (7, "calendar", "Calendar"),
    (7, "timer", "Timer"),
    (7, "clipboard", "Clipboard"),
    (7, "wallpaper", "Wallpaper"),
    (7, "game", "Game mode"),
    (7, "power", "Power menu"),
    (8, "idle", "When nobody is there"),
    (8, "lock", "Lock screen"),
    (8, "night", "Night light"),
];

/// What says too little by itself.
const NAMES: [(&str, &str); 21] = [
    ("view-ms", "The view moves"),
    ("switcher-delay-ms", "Alt+Tab shows its list after"),
    ("open-ms", "A window opens"),
    ("open-scale", "It begins this small"),
    ("close-ms", "A window closes"),
    ("move-ms", "A window glides to its place"),
    ("tag-ms", "Another tag"),
    ("focus-ms", "The border changes color"),
    ("layer-ms", "Bars and menus fade"),
    ("root-color", "Color of the canvas"),
    ("fullscreen-bg", "Behind a fullscreen window"),
    ("warp-cursor", "The pointer goes along with the focus"),
    ("sloppy-focus", "The pointer gives the keyboard"),
    ("focus-in-view", "A window that shows has the keyboard"),
    ("per-window-layout", "A keyboard layout for each window"),
    ("capture-dmabuf", "Screen sharing without copies"),
    ("offscreen-marks", "Marks for windows out of view"),
    ("session-restore", "Windows go back to where they were"),
    ("wake-on-input", "Keys and mouse turn the screen on"),
    ("hdr-brightest", "HDR: 100% is"),
    ("dim-by", "How much darker"),
];

/// What pages and groups are called, and settings that have a name of their own.
#[cfg(test)]
pub fn headings() -> impl Iterator<Item = &'static str> {
    let groups = UWC.iter().map(|u| u.1).chain(OBLONG.iter().map(|o| o.2));
    let own = ["Other", "Keyboard", "Mouse", "Touchpad", "A key of your own", "New: run a command"];
    let monitor = ["Resolution and refresh rate", "Scale", "Turned", "Place", "Variable refresh rate", "Color profile"];
    let hdr = ["HDR: white", "HDR: brightest"];
    PAGES.into_iter().chain(groups).chain(own).chain(monitor).chain(hdr).chain(NAMES.map(|n| n.1))
}

/// "hold-delay" is "Hold delay".
fn pretty(s: &str) -> String {
    if let Some((_, name)) = NAMES.iter().find(|n| n.0 == s) {
        return (*name).into();
    }
    let s = s.trim_end_matches("-ms").replace('-', " ");
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

// ---- oblong -----------------------------------------------------------------------------------

const DEFAULTS: &str = include_str!("../../config.def.kdl");

/// What the reader of the config says about a value that cannot be right tells what would be.
fn probe(w: &Way) -> Option<Kind> {
    let with = |value: &str| match Config::default().with(&edit::set("", w, value).ok()?) {
        Ok(_) => Some(String::new()),
        Err(e) => Some(e),
    };
    let wrong = with("\"?\"")?;
    let after = |s: &str, mark: &str| s.split_once(mark).map(|p| p.1.to_string());
    if let Some(range) = after(&wrong, "a number from ") {
        let (min, max) = range.split_once(" to ")?;
        let (min, max) = (min.parse().ok()?, max.parse().ok()?);
        return Some(Kind::Number { min, max, step: 1.0 });
    }
    if wrong.contains("true or false") {
        return Some(Kind::Flag);
    }
    if wrong.contains("a time") {
        return Some(Kind::Time { never: wrong.contains("\"never\"") });
    }
    if wrong.contains("a color") {
        return Some(Kind::Color);
    }
    if let Some(all) = after(&wrong, "one of ") {
        return Some(Kind::Words(all.split(", ").map(|w| edit::quoted(w.trim_matches('"'))).collect()));
    }
    if let Some((a, b)) =
        after(&wrong, "` is ").and_then(|s| Some((s.split_once(" or ")?.0.into(), after(&s, " or ")?)))
    {
        let words: [String; 2] = [a, b];
        if words.iter().all(|w| w.starts_with('"') && w.ends_with('"')) {
            return Some(Kind::Words(words.into()));
        }
    }
    let two = with("\"?\" \"?\"")?;
    Some(if two.contains("a text") || two.contains("too many") { Kind::Text } else { Kind::List })
}

/// What is written behind a setting, and in the lines above it.
fn words_at(text: &str, start: usize, end: usize) -> (String, String) {
    let line = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let rest = text[end..].lines().next().unwrap_or("");
    let beside = rest.split_once("//").map_or("", |r| r.1).trim().to_string();
    let mut above: Vec<&str> = Vec::new();
    for l in text[..line].lines().rev() {
        match l.trim().strip_prefix("//") {
            Some(l) => above.insert(0, l.trim()),
            None => break,
        }
    }
    (beside, above.join(" "))
}

/// Every setting of oblong, as it is with this config and that of the system under it.
pub fn oblong(text: &str, system: &str) -> Vec<Item> {
    let mut all = Vec::new();
    let nodes = kdl::parse(DEFAULTS).unwrap_or_default();
    for n in &nodes {
        let Some((page, _, group)) = OBLONG.iter().find(|o| o.1 == n.name) else { continue };
        let mut add = |w: Way, name: String, n: &kdl::Node| {
            let Some(mut kind) = probe(&w) else { return };
            if let Kind::Number { min, max, step } = &mut kind {
                *step = match *max - *min {
                    d if d <= 10.0 => 0.1,
                    d if d < 900.0 => 1.0,
                    _ if n.name == "night" => 100.0,
                    _ => 10.0,
                };
            }
            let default = edit::get(system, &w).or_else(|| edit::get(DEFAULTS, &w)).unwrap_or_default();
            let value = edit::get(text, &w).unwrap_or_else(|| default.clone());
            // (A flag may stand there without a value.)
            let value = if kind == Kind::Flag && value.is_empty() { "true".into() } else { value };
            let (about, more) = words_at(DEFAULTS, n.at.all.start, n.at.all.end);
            let (page, group) = (*page, (*group).to_string());
            all.push(Item { app: App::Oblong, way: w, page, group, name, kind, value, default, about, more });
        };
        if !n.args.is_empty() {
            add(way(&[&n.name]), pretty(&n.name), n);
        }
        for (p, _) in &n.props {
            add(way(&[&n.name, p]), pretty(&format!("{} {p}", n.name)), n);
        }
        for k in &n.kids {
            if k.kids.is_empty() {
                add(way(&[&n.name, &k.name]), pretty(&k.name), k);
            }
            for kk in &k.kids {
                add(way(&[&n.name, &k.name, &kk.name]), pretty(&format!("{} {}", k.name, kk.name)), kk);
            }
        }
    }
    all
}

// ---- uwc --------------------------------------------------------------------------------------

/// The answer to `describe`.
#[derive(Deserialize, Default)]
pub struct Described {
    pub config: Option<PathBuf>,
    pub options: Vec<Opt>,
}

#[derive(Deserialize)]
pub struct Opt {
    name: String,
    kind: String,
    #[serde(default)]
    words: Vec<String>,
    range: Option<(f64, f64)>,
    value: serde_json::Value,
    default: serde_json::Value,
    about: String,
    more: String,
}

impl Described {
    /// What this option is, if it is a text.
    pub fn text(&self, name: &str) -> Option<String> {
        self.options.iter().find(|o| o.name == name)?.value.as_str().map(String::from)
    }
}

fn fits(pattern: &str, name: &str) -> bool {
    match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
        (Some(p), Some(_)) => name.contains(p.trim_end_matches('*')),
        (Some(end), _) => name.ends_with(end),
        (_, Some(start)) => name.starts_with(start),
        _ => name == pattern,
    }
}

/// JSON as it is written in the config. (A gradient is its colors.)
fn written(v: &serde_json::Value) -> String {
    use serde_json::Value as V;
    match v {
        V::String(s) => edit::quoted(s),
        V::Array(a) => a.iter().map(written).collect::<Vec<_>>().join(" "),
        V::Object(o) => o.get("colors").map(written).unwrap_or_default(),
        V::Null => String::new(),
        V::Number(n) => n.as_f64().map_or(n.to_string(), |n| ((n * 1000.0).round() / 1000.0).to_string()),
        other @ V::Bool(_) => other.to_string(),
    }
}

/// How much an arrow key changes a number: about a hundredth of what makes sense, in round numbers.
fn step(name: &str, whole: bool, (min, max): (f64, f64), default: f64) -> f64 {
    if name.ends_with("-ms") {
        return if default.abs() >= 1000.0 { 100.0 } else { 10.0 };
    }
    let much = if default.abs() > 0.0 { default.abs().min(max - min) } else { (max - min).min(20.0) };
    let step = match much {
        _ if max >= 100.0 && min == 0.0 && default.fract() == 0.0 => 1.0,
        m if m <= 1.0 || max <= 3.0 => 0.05,
        m if m <= 8.0 && max <= 20.0 => 0.1,
        m if m < 100.0 => 1.0,
        m if m < 1000.0 => 10.0,
        _ => 100.0,
    };
    if whole {
        f64::max(step, 1.0)
    } else {
        step
    }
}

pub fn uwc(d: &Described) -> Vec<Item> {
    let one = |o: &Opt| {
        let place = UWC.iter().find(|p| p.2.iter().any(|p| fits(p, &o.name)));
        let (page, group) = place.map_or((5, "Other"), |p| (p.0, p.1));
        let kind = match o.kind.as_str() {
            "flag" => Kind::Flag,
            "color" => Kind::Color,
            "words" => {
                let written = |w: &String| if w == "true" || w == "false" { w.clone() } else { edit::quoted(w) };
                Kind::Words(o.words.iter().map(written).collect())
            }
            kind @ ("number" | "whole") => {
                let range = o.range.unwrap_or((-1e6, 1e6));
                let step = step(&o.name, kind == "whole", range, o.default.as_f64().unwrap_or(0.0));
                Kind::Number { min: range.0, max: range.1, step }
            }
            "gradient" => Kind::List,
            _ => Kind::Text,
        };
        let mut value = written(&o.value);
        let mut default = written(&o.default);
        if kind == Kind::Color {
            (value, default) = (short(&value), short(&default));
        }
        Item {
            app: App::Uwc,
            way: way(&["options", &o.name]),
            page,
            group: group.into(),
            name: pretty(&o.name),
            kind,
            value,
            default,
            about: o.about.clone(),
            more: o.more.clone(),
        }
    };
    d.options.iter().map(one).collect()
}

/// A color that nothing shows through does not say so.
fn short(color: &str) -> String {
    match color.strip_suffix("ff\"") {
        Some(c) if c.len() == 8 => format!("{c}\""),
        _ => color.into(),
    }
}

// ---- monitors and input devices ---------------------------------------------------------------

/// The name under which uwc's config has a monitor: the one that counts of those that are there, or else its own. That of
/// its port may be another one after a restart, when there is more than one video card.
fn section<'a>(m: &'a Monitor, text: &str) -> &'a str {
    let id = m.id.as_deref();
    // (Without the serial number.)
    let short = id.and_then(|id| id.rsplit_once(' ')).map(|(short, _)| short);
    let there = |name: &&str| edit::get(text, &way(&[&format!("monitor {name}")])).is_some();
    [id, short, Some(&m.name)].into_iter().flatten().find(there).or(id).unwrap_or(&m.name)
}

/// `text` is uwc's config. (What an included file says about them is not seen here; what is set here counts over it, if
/// it comes later.)
pub fn monitors(all: &[Monitor], text: &str) -> Vec<Item> {
    let mut items = Vec::new();
    for m in all {
        let section = format!("monitor {}", section(m, text));
        let mut add = |name: &str, option: &str, kind, now: Option<String>, default: &str, about: &str| {
            let way = way(&[&section, option]);
            let set = edit::get(text, &way).map(|v| if v.is_empty() { "true".into() } else { v });
            let value = set.clone().or(now).unwrap_or_else(|| default.into());
            // (What the monitor does by itself is the default, whatever that is.)
            let default = if set.is_none() { value.clone() } else { default.to_string() };
            items.push(Item {
                app: App::Uwc,
                way,
                page: 0,
                group: m.name.clone(),
                name: name.into(),
                kind,
                value,
                default,
                about: about.into(),
                more: String::new(),
            });
        };
        let word = |all: &[&str]| Kind::Words(all.iter().map(|w| edit::quoted(w)).collect());
        // (Rounded: that is how the config finds the nearest one.)
        let mode = |o: &crate::uwc::Mode| format!("{} {} {}", o.width, o.height, (o.refresh * 100.0).round() / 100.0);
        if !m.modes.is_empty() {
            let mut modes: Vec<_> = m.modes.iter().collect();
            modes
                .sort_by(|a, b| (b.width * b.height, b.refresh).partial_cmp(&(a.width * a.height, a.refresh)).unwrap());
            let mut words: Vec<_> = modes.iter().map(|o| mode(o)).collect();
            words.dedup();
            let of = |f: fn(&crate::uwc::Mode) -> bool| m.modes.iter().find(|o| f(o)).map(mode);
            let own = of(|o| o.preferred).unwrap_or_default();
            add(
                "Resolution and refresh rate",
                "mode",
                Kind::Words(words),
                of(|o| o.current),
                &own,
                "width, height, Hz",
            );
        }
        let scale = Kind::Number { min: 0.5, max: 4.0, step: 0.05 };
        add("Scale", "scale", scale, Some(m.scale.to_string()), "1", "how large everything is");
        let turned = ["normal", "90", "180", "270", "flipped", "flipped-90", "flipped-180", "flipped-270"];
        add("Turned", "transform", word(&turned), None, "\"normal\"", "for a monitor that stands on its side");
        add("Place", "position", Kind::List, None, "", "x and y of its top-left corner, beside the others");
        let vrr = "variable refresh rate (FreeSync, G-Sync); \"fullscreen\" is only for games and films";
        add(
            "Variable refresh rate",
            "vrr",
            word(&["off", "fullscreen", "on"]),
            Some(edit::quoted(&m.vrr)),
            "\"off\"",
            vrr,
        );
        if m.hdr_capable || m.hdr.is_some() {
            add("HDR", "hdr", Kind::Flag, None, "false", "when uwc starts; the controls turn it on and off");
            let white = Kind::Number { min: 40.0, max: 10000.0, step: 10.0 };
            add("HDR: white", "hdr-white", white, None, "203", "how bright white is, in cd/m² (nits)");
            let peak = Kind::Number { min: 100.0, max: 10000.0, step: 50.0 };
            add("HDR: brightest", "hdr-peak", peak, None, "1000", "if the monitor does not say, or is wrong about it");
        }
        let icc = "a file with the colors of this monitor, from measuring it or from its maker";
        add("Color profile", "icc", Kind::Text, None, "\"\"", icc);
    }
    items
}

pub fn input(text: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let mut add = |group: &str, block: &str, option: &str, kind, default: &str, about: &str| {
        let way = way(&["input", block, option]);
        let value = edit::get(text, &way).map(|v| if v.is_empty() { "true".into() } else { v });
        items.push(Item {
            app: App::Uwc,
            way,
            page: 1,
            group: group.into(),
            name: pretty(option.trim_start_matches("xkb-")),
            kind,
            value: value.unwrap_or_else(|| default.into()),
            default: default.into(),
            about: about.into(),
            more: String::new(),
        });
    };
    let word = |all: &[&str]| Kind::Words(all.iter().map(|w| edit::quoted(w)).collect());
    let (g, k) = ("Keyboard", "keyboard");
    add(g, k, "xkb-layout", Kind::Text, "\"\"", "\"us\", \"de\", or several: \"us,de\"");
    add(g, k, "xkb-variant", Kind::Text, "\"\"", "of the layout, like \"intl\" or \"nodeadkeys\"");
    let options = "\"compose:ralt\", \"ctrl:nocaps\", \"grp:alt_shift_toggle\"; with commas between them";
    add(g, k, "xkb-options", Kind::Text, "\"\"", options);
    let rate = Kind::Number { min: 1.0, max: 100.0, step: 1.0 };
    add(g, k, "repeat-rate", rate, "25", "how often a key comes again while it is held, in a second");
    add(
        g,
        k,
        "repeat-delay",
        Kind::Number { min: 100.0, max: 2000.0, step: 50.0 },
        "600",
        "how long before it does, in ms",
    );
    add(g, k, "numlock", Kind::Flag, "false", "Num Lock is on when uwc starts");
    let speed = Kind::Number { min: -1.0, max: 1.0, step: 0.1 };
    let factor = Kind::Number { min: 0.1, max: 10.0, step: 0.1 };
    let profile = word(&["adaptive", "flat"]);
    for (g, b, natural) in [("Mouse", "mouse", "false"), ("Touchpad", "touchpad", "true")] {
        add(g, b, "accel-speed", speed.clone(), "0", "how fast the pointer is, from -1 to 1");
        add(
            g,
            b,
            "accel-profile",
            profile.clone(),
            "\"adaptive\"",
            "\"flat\": the same whether you move fast or slowly",
        );
        add(g, b, "natural-scroll", Kind::Flag, natural, "what is on the screen goes with your fingers");
        add(g, b, "scroll-factor", factor.clone(), "1", "programs scroll this much further");
        add(g, b, "left-handed", Kind::Flag, "false", "the buttons the other way round");
    }
    let (g, b) = ("Touchpad", "touchpad");
    add(g, b, "tap", Kind::Flag, "true", "a tap is a click");
    add(g, b, "tap-and-drag", Kind::Flag, "true", "a tap and then a touch holds it");
    add(g, b, "disable-while-typing", Kind::Flag, "true", "");
    add(g, b, "scroll-method", word(&["two-finger", "edge", "on-button-down", "none"]), "\"two-finger\"", "");
    let click = "\"clickfinger\": two fingers are the right button, three the middle one";
    add(g, b, "click-method", word(&["button-areas", "clickfinger", "none"]), "\"button-areas\"", click);
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(all: &'a [Item], w: &[&str]) -> &'a Item {
        all.iter().find(|i| i.way == way(w)).unwrap_or_else(|| panic!("{w:?}"))
    }

    #[test]
    fn oblongs_own() {
        let all = oblong("bar { height 40; clock { format \"%H\"; } }\nidle { fullscreen; }", "");
        let height = find(&all, &["bar", "height"]);
        assert_eq!((height.value.as_str(), height.default.as_str(), height.changed()), ("40", "28", true));
        assert_eq!(height.kind, Kind::Number { min: 8.0, max: 400.0, step: 1.0 });
        assert_eq!(find(&all, &["bar", "clock", "format"]).name, "Clock format");
        assert_eq!(find(&all, &["bar", "position"]).kind, Kind::Words(vec!["\"top\"".into(), "\"bottom\"".into()]));
        assert_eq!(find(&all, &["notifications", "position"]).kind, {
            let all = ["top-left", "top", "top-right", "bottom-left", "bottom", "bottom-right"];
            Kind::Words(all.iter().map(|w| edit::quoted(w)).collect())
        });
        assert_eq!(find(&all, &["idle", "dim"]).kind, Kind::Time { never: true });
        assert_eq!(find(&all, &["bar", "linger"]).kind, Kind::Time { never: false });
        assert_eq!(find(&all, &["idle", "fullscreen"]).value, "true");
        assert_eq!(find(&all, &["colors", "accent"]).kind, Kind::Color);
        assert_eq!(find(&all, &["font"]).kind, Kind::Text);
        assert!(matches!(find(&all, &["font", "size"]).kind, Kind::Number { .. }));
        for w in [["bar", "left"], ["idle", "awake"], ["power", "show"], ["night", "schedule"]] {
            assert_eq!(find(&all, &w).kind, Kind::List, "{w:?}");
        }
        let shift = find(&all, &["bar", "shift"]);
        assert!(shift.about.starts_with("against burn-in"), "{shift:?}");
        assert!(find(&all, &["bar", "show"]).more.starts_with("When it is on the screen"));
        assert_eq!(line(&shift.way, "2"), "bar { shift 2; }");
        // Every setting in the example is here, but for those of the login screen.
        for i in &all {
            assert!(edit::get(DEFAULTS, &i.way).is_some(), "{i:?}");
        }
        assert!(all.len() > 60, "{}", all.len());
    }

    #[test]
    fn those_of_uwc() {
        let d: Described = serde_json::from_str(
            r##"{"event": "described", "config": "/c", "options": [
                {"name": "corner-radius", "kind": "number", "range": [0, 200], "value": 0.0, "default": 10.0,
                 "about": "rounded", "more": ""},
                {"name": "focus-color", "kind": "color", "value": "#005577ff", "default": "#00557780", "about": "", "more": ""},
                {"name": "background-grid", "kind": "words", "words": ["none", "dots"], "value": "dots", "default": "none",
                 "about": "", "more": ""},
                {"name": "brand-new", "kind": "whole", "value": 3, "default": 3, "about": "", "more": ""}]}"##,
        )
        .unwrap();
        let all = uwc(&d);
        assert_eq!((all[0].value.as_str(), all[0].default.as_str(), all[0].page), ("0", "10", 2));
        assert_eq!((all[1].value.as_str(), all[1].default.as_str()), ("\"#005577\"", "\"#00557780\""));
        assert_eq!(all[2].kind, Kind::Words(vec!["\"none\"".into(), "\"dots\"".into()]));
        assert_eq!((all[3].group.as_str(), all[3].page), ("Other", 5), "one that this oblong does not know yet");
        assert_eq!(line(&all[2].way, "\"dots\""), "options { background-grid \"dots\"; }");
    }

    #[test]
    fn what_is_typed() {
        let number = Kind::Number { min: 0.0, max: 10.0, step: 1.0 };
        assert_eq!((number.read(" 2,50 "), number.read("11").is_err()), (Ok("2.5".into()), true));
        assert_eq!(
            (Kind::Color.read("ff8800"), Kind::Color.read("uwc")),
            (Ok("\"#ff8800\"".into()), Ok("\"uwc\"".into()))
        );
        assert_eq!(Kind::List.read("mpv, steam_app_*").unwrap(), "\"mpv\" \"steam_app_*\"");
        assert_eq!(
            (Kind::List.read("1920 0").unwrap(), Kind::List.read("\"a b\" \"c").is_err()),
            ("1920 0".into(), true)
        );
        assert_eq!((bare("\"tags\" \"title\""), bare("\"a b\" \"c\"")), ("tags title".into(), "\"a b\" \"c\"".into()));
        let t = |t: &str, by, never| longer(t, by, never).unwrap_or_default();
        assert_eq!([t("5m", 1.0, true), t("1m", -1.0, true), t("never", 1.0, true)], ["6m", "never", "1m"]);
        assert_eq!([t("200ms", -1.0, false), t("0ms", -1.0, false), t("never", -1.0, true)], ["150ms", "0ms", ""]);
    }

    #[test]
    fn a_monitor() {
        let m: Monitor = serde_json::from_str(
            r#"{"name": "DP-1", "scale": 1.5, "vrr": "on", "modes": [
                {"width": 1920, "height": 1080, "refresh": 60.0, "current": true, "preferred": false},
                {"width": 3440, "height": 1440, "refresh": 279.961, "current": false, "preferred": true},
                {"width": 3440, "height": 1440, "refresh": 59.94, "current": false, "preferred": false}]}"#,
        )
        .unwrap();
        let all = monitors(std::slice::from_ref(&m), "monitor \"DP-1\" { scale 2; }");
        let mode = find(&all, &["monitor DP-1", "mode"]);
        assert_eq!(mode.kind, {
            Kind::Words(vec!["3440 1440 279.96".into(), "3440 1440 59.94".into(), "1920 1080 60".into()])
        });
        assert_eq!((mode.value.as_str(), mode.shown().as_str()), ("1920 1080 60", "1920 x 1080, 60 Hz"));
        assert_eq!(line(&mode.way, "1 2 3"), "monitor \"DP-1\" { mode 1 2 3; }");
        assert_eq!(find(&all, &["monitor DP-1", "scale"]).value, "2");
        assert_eq!(find(&all, &["monitor DP-1", "vrr"]).value, "\"on\"");
        // By its own name, unless the config has it by another one.
        let m = Monitor { id: Some("DEL AW2725D 5X".into()), ..m };
        let by = |text: &str| monitors(std::slice::from_ref(&m), text)[0].way[0].of.clone().unwrap();
        assert_eq!((by(""), by("monitor \"DP-1\" { }")), ("DEL AW2725D 5X".into(), "DP-1".into()));
        assert_eq!(by("monitor \"DEL AW2725D\" { }\nmonitor \"DP-1\" { }"), "DEL AW2725D");
        assert_eq!(by("monitor \"HDMI-A-1\" { }"), "DEL AW2725D 5X");
        let all = input("input { touchpad { tap; accel-speed 0.3; } }");
        assert_eq!(find(&all, &["input", "touchpad", "tap"]).value, "true");
        assert_eq!(find(&all, &["input", "touchpad", "accel-speed"]).value, "0.3");
        assert_eq!(find(&all, &["input", "mouse", "accel-speed"]).value, "0");
    }
}

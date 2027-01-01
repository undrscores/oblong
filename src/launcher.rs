//! The launcher: a line to type in, and below it the applications that fit, what oblong itself can do, and what a
//! calculation comes to.

use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

use crate::apps::{self, App, Used};
use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};
use crate::ipc::Request;
use crate::keys::{key, step, Key};
use crate::reminders::Reminder;
use crate::uwc::State;
use crate::{presets, symbols, words};

/// Commands of oblong that can be found too: what they are called, other words for it, and the command.
pub const OWN: [(&str, &str, &str); 26] = [
    ("Lock the screen", "", "lock"),
    ("Power menu", "shut down restart reboot log out off", "power"),
    ("Volume, brightness and more", "controls sound speakers microphone", "controls"),
    ("Network", "wi-fi wifi wireless internet vpn", "network"),
    ("Bluetooth", "headphones devices pair", "bluetooth"),
    ("Clipboard", "copied history paste", "clipboard"),
    ("Keys", "shortcuts binds hotkeys help keyboard", "keys"),
    ("Screenshot", "picture of a part or a window", "screenshot"),
    ("Screenshot of the screen", "picture monitor", "screenshot screen"),
    ("Screenshot to draw on", "picture edit annotate arrow redact crop", "screenshot edit"),
    ("Copy text from the screen", "read ocr picture", "screenshot text"),
    ("Record the screen", "video film stop recording", "record"),
    ("Record a part of the screen", "video film", "record part"),
    ("Pick a color", "colour picker pipette", "color"),
    ("Night light", "warm blue red", "night"),
    ("HDR on or off", "", "hdr"),
    ("Do not disturb", "quiet silent notifications", "quiet"),
    ("Stay awake", "caffeine idle inhibit screen on", "awake"),
    ("Game mode", "gaming play performance", "game"),
    ("Notifications", "missed", "notifications"),
    ("Calendar", "month week date", "calendar"),
    ("Map of the canvas", "overview windows", "canvas"),
    ("Rules for a program", "window always tag float open", "rules"),
    ("Programs that run", "task manager kill end stop process cpu memory busy", "tasks"),
    ("Presets", "saved windows layout session canvas", "presets"),
    ("Wallpaper", "background picture image", "wallpaper"),
];
/// Before the command in the `id` of those.
const OURS: &str = "oblong:";
/// Before uwc's command in the `id` of a window or a place on the canvas.
const UWC: &str = "uwc:";
/// Before the text in the `id` of one that was written down.
const JOT: &str = "note:";
/// Before the time and the text in the `id` of a reminder.
const REMINDER: &str = "reminder:";
/// Before its name in the `id` of a preset.
const PRESET: &str = "preset:";

/// What is typed is something by itself.
#[derive(Clone, PartialEq, Debug)]
struct Special {
    text: String,
    about: &'static str,
    then: Then,
}

/// `> command`, a timer, or a calculation.
fn special(typed: &str) -> Option<Special> {
    let typed = typed.trim();
    if let Some(run) = typed.strip_prefix('>').map(str::trim) {
        let text = if run.is_empty() { t!("a command").into() } else { run.to_string() };
        return Some(Special { text, about: t!("run it"), then: Then::Run(run.into()) });
    }
    if let Ok(timer @ Request::Timer(Some(_))) = Request::parse(typed) {
        return Some(Special { text: typed.into(), about: t!("start it"), then: Then::Ask(timer) });
    }
    let note = |w: &str| ["note", t!("note")].contains(&w.to_lowercase().as_str());
    if let Some((_, what)) = typed.split_once(' ').filter(|(w, _)| note(w)) {
        let what = what.trim().to_string();
        return Some(Special { text: what.clone(), about: t!("write it down"), then: Then::Jot(what) });
    }
    let (word, rest) = typed.split_once(' ').unwrap_or((typed, ""));
    let is = |en: &str, own: &str| [en, own].contains(&word.to_lowercase().as_str());
    if is("remind", t!("remind")) {
        let now = jiff::Zoned::now();
        let r = crate::reminders::parse(rest, &now)?;
        let text = format!("{}  {}", r.when(&now), r.text).trim_end().to_string();
        return Some(Special { text, about: t!("say it then"), then: Then::Ask(Request::Remind(Some(r))) });
    }
    if is("save", t!("save")) && !rest.trim().is_empty() {
        let name = rest.trim().to_string();
        let then = Then::Ask(Request::Preset(presets::Do::Save(name.clone())));
        return Some(Special { text: name, about: t!("save the open windows as this"), then });
    }
    let text = crate::calc::answer(typed)?;
    Some(Special { then: Then::Copy(text.clone()), text, about: t!("copy it") })
}

pub struct Launcher {
    apps: Vec<App>,
    /// Emoji and signs, when they are looked for.
    signs: Option<Vec<App>>,
    used: Used,
    pub typed: String,
    /// It is above what was found.
    special: Option<Special>,
    found: Vec<usize>,
    /// Which of them is chosen, and which is the first that shows.
    at: usize,
    top: usize,
}

/// What a key or a click comes to.
#[derive(Clone, PartialEq, Debug)]
pub enum Then {
    Stay,
    Close,
    Start(App),
    /// This command, in a shell.
    Run(String),
    Copy(String),
    /// Write this down, or take it away again.
    Jot(String),
    Unjot(String),
    /// Forget this reminder, or the preset with this name.
    Unremind(Reminder),
    Unsave(String),
    /// Of oblong itself.
    Ask(Request),
    /// A command for uwc.
    Uwc(String),
}

/// The windows of every tag, the zones of uwc, and the bookmarks of what `monitor` shows.
pub fn places(s: &State, monitor: &str) -> Vec<App> {
    let line = |t: &str| t.replace(|c: char| c.is_control(), " ");
    let tag_of = |tags: u32| tags.trailing_zeros() + 1;
    let place = |command: String, name: String, about: String, keywords: String| App {
        id: format!("{UWC}{command}"),
        name,
        about,
        keywords,
        ..Default::default()
    };
    let windows = s.windows.iter().filter(|w| !w.name().is_empty()).map(|w| {
        let keywords = format!("{} {}", w.app_id, t!("window"));
        place(format!("focus {}", w.id), w.name(), t!("window, tag {}", tag_of(w.tags)), keywords)
    });
    let zones = s.zones.iter().map(|z| {
        let keywords = format!("{} zone", t!("zone"));
        place(format!("zone goto {}", line(&z.name)), line(&z.name), t!("zone, tag {}", z.tag), keywords)
    });
    let tags = s.monitor(monitor).into_iter().flat_map(|m| m.tags.iter().filter(|t| t.active));
    let bookmarks = tags.flat_map(|t| &t.bookmarks).map(|b| {
        let name = t!("Bookmark {}", b.n);
        place(format!("bookmark goto {}", b.n), name, t!("on the canvas").into(), "bookmark".into())
    });
    windows.chain(zones).chain(bookmarks).collect()
}

/// What was written down, the last first.
pub fn jots(all: Vec<String>) -> impl Iterator<Item = App> {
    all.into_iter().rev().map(jot)
}

pub fn reminders(all: &[Reminder]) -> impl Iterator<Item = App> + '_ {
    let now = jiff::Zoned::now();
    all.iter().map(move |r| App {
        id: format!("{REMINDER}{} {}", r.at, r.text),
        name: if r.text.is_empty() { t!("Reminder").into() } else { r.text.clone() },
        about: r.when(&now),
        keywords: format!("remind reminder {}", t!("remind")),
        ..Default::default()
    })
}

pub fn presets(all: &presets::Presets) -> impl Iterator<Item = App> + '_ {
    all.iter().map(|(name, preset)| App {
        id: format!("{PRESET}{name}"),
        name: name.clone(),
        about: t!("preset, {} windows", preset.windows.len()),
        keywords: format!("preset {}", t!("save")),
        ..Default::default()
    })
}

fn jot(text: String) -> App {
    let keywords = format!("note {}", t!("note"));
    App { id: format!("{JOT}{text}"), about: t!("note").into(), name: text, keywords, ..Default::default() }
}

fn row(c: &Config) -> f32 {
    (c.font_size * 2.0).round()
}

pub fn size(c: &Config) -> (u32, u32) {
    let lines = c.launcher.lines as f32 + 1.0;
    (c.launcher.width as u32, (lines * row(c) + 3.0 * c.border.ceil()) as u32)
}

impl Launcher {
    /// `more`: what else can be found, from [`places`], [`jots`], [`reminders`] and [`presets`].
    pub fn new(more: Vec<App>) -> Self {
        let own = OWN.iter().map(|(name, words, command)| App {
            id: format!("{OURS}{command}"),
            name: words::get(name).to_string(),
            // (In English too: that is how it is in the README.)
            keywords: format!("{words} {name}"),
            ..Default::default()
        });
        Self::with(apps::all().into_iter().chain(own).chain(more).collect(), Used::read())
    }

    fn with(apps: Vec<App>, used: Used) -> Self {
        let mut l =
            Self { apps, signs: None, used, typed: String::new(), special: None, found: Vec::new(), at: 0, top: 0 };
        l.search();
        l
    }

    fn search(&mut self) {
        (self.at, self.top) = (0, 0);
        self.signs =
            self.typed.trim_start().strip_prefix(':').map(|t| symbols::search(t, &self.used, words::number_now()));
        if let Some(signs) = &self.signs {
            (self.special, self.found) = (None, (0..signs.len()).collect());
            return;
        }
        self.special = special(&self.typed);
        self.found = match &self.special {
            Some(Special { then: Then::Run(_), .. }) => Vec::new(),
            _ => apps::search(&self.apps, &self.used, &self.typed),
        };
        // (They are found, but not in the way of the applications.)
        if self.typed.trim().is_empty() {
            self.found.retain(|i| ![OURS, UWC, JOT, REMINDER, PRESET].iter().any(|p| self.apps[*i].id.starts_with(p)));
        }
    }

    /// The names that show, for `oblong state`.
    pub fn names(&self, lines: usize) -> Vec<&str> {
        (self.top..self.len().min(self.top + lines)).map(|i| self.row(i).0).collect()
    }

    pub fn chosen(&self) -> Option<&str> {
        (self.at < self.len()).then(|| self.row(self.at).0)
    }

    fn len(&self) -> usize {
        self.found.len() + usize::from(self.special.is_some())
    }

    fn app(&self, i: usize) -> Option<&App> {
        let i = i.checked_sub(usize::from(self.special.is_some()))?;
        self.found.get(i).map(|i| &self.signs.as_ref().unwrap_or(&self.apps)[*i])
    }

    /// What it is called, and what it is.
    fn row(&self, i: usize) -> (&str, &str) {
        match (self.app(i), &self.special) {
            (Some(a), _) => (&a.name, &a.about),
            (None, Some(s)) => (&s.text, s.about),
            _ => ("", ""),
        }
    }

    fn go(&mut self, to: usize, lines: usize) {
        self.at = to.min(self.len().saturating_sub(1));
        self.top = self.top.clamp((self.at + 1).saturating_sub(lines), self.at);
    }

    fn start(&mut self) -> Then {
        let Some(app) = self.app(self.at).cloned() else {
            let then = self.special.as_ref().map(|s| s.then.clone()).filter(|t| *t != Then::Run(String::new()));
            return then.unwrap_or(Then::Stay);
        };
        // (Not remembered: the numbers of windows are others the next time.)
        if let Some(command) = app.id.strip_prefix(UWC) {
            return Then::Uwc(command.into());
        }
        if let Some(text) = app.id.strip_prefix(JOT) {
            return Then::Copy(text.into());
        }
        if let Some((_, text)) = app.id.strip_prefix(REMINDER).and_then(|r| r.split_once(' ')) {
            return if text.is_empty() { Then::Stay } else { Then::Copy(text.into()) };
        }
        if let Some(name) = app.id.strip_prefix(PRESET) {
            return Then::Ask(Request::Preset(presets::Do::Bring(name.into())));
        }
        self.used.started(&app.id);
        if let Some(sign) = app.id.strip_prefix(symbols::SIGN) {
            return Then::Copy(sign.into());
        }
        match app.id.strip_prefix(OURS).map(Request::parse) {
            Some(Ok(r)) => Then::Ask(r),
            _ => Then::Start(app),
        }
    }

    /// What is chosen was written down, or saved: away with it.
    fn forget(&mut self) -> Then {
        let id = self.app(self.at).map(|a| a.id.clone()).unwrap_or_default();
        let then = if let Some(text) = id.strip_prefix(JOT) {
            Then::Unjot(text.into())
        } else if let Some(name) = id.strip_prefix(PRESET) {
            Then::Unsave(name.into())
        } else if let Some((at, text)) = id.strip_prefix(REMINDER).and_then(|r| r.split_once(' ')) {
            Then::Unremind(Reminder { at: at.parse().unwrap_or_default(), text: text.into() })
        } else {
            return Then::Stay;
        };
        if let Some(i) = self.apps.iter().position(|a| a.id == id) {
            self.apps.remove(i);
        }
        let at = self.at;
        self.search();
        self.at = at.min(self.len().saturating_sub(1));
        then
    }

    pub fn key(&mut self, e: &KeyEvent, held: Modifiers, lines: usize) -> Then {
        if let Some(k) = key(e.keysym, held, true) {
            match k {
                Key::Close => return Then::Close,
                Key::Choose => return self.start(),
                Key::Remove => return self.forget(),
                Key::Up => self.go(self.at.saturating_sub(lines), lines),
                Key::Down => self.go(self.at + lines, lines),
                k => self.go(step(self.at, self.len(), k).unwrap_or(self.at), lines),
            }
            return Then::Stay;
        }
        match e.keysym {
            Keysym::BackSpace if held.ctrl => self.cut_word(),
            Keysym::BackSpace => {
                if self.typed.pop().is_some() {
                    self.search();
                }
            }
            Keysym::u if held.ctrl => {
                self.typed.clear();
                self.search();
            }
            Keysym::w if held.ctrl => self.cut_word(),
            _ if held.ctrl || held.alt || held.logo => (),
            _ => {
                let text = e.utf8.as_deref().unwrap_or("");
                if !text.is_empty() && !text.contains(char::is_control) && self.typed.len() < 200 {
                    self.typed.push_str(text);
                    self.search();
                }
            }
        }
        Then::Stay
    }

    fn cut_word(&mut self) {
        let rest = self.typed.trim_end();
        self.typed.truncate(rest.rfind(' ').map_or(0, |i| i + 1));
        self.search();
    }

    fn row_at(&self, p: (f32, f32), c: &Config) -> Option<usize> {
        let y = p.1 - 2.0 * c.border.ceil() - row(c);
        let i = self.top + (y / row(c)).max(0.0) as usize;
        (y >= 0.0 && i < self.len() && i < self.top + c.launcher.lines).then_some(i)
    }

    /// The pointer moved here: what it is on is chosen. Whether that changed something.
    pub fn hover(&mut self, p: (f32, f32), c: &Config) -> bool {
        self.row_at(p, c).is_some_and(|i| std::mem::replace(&mut self.at, i) != i)
    }

    pub fn click(&mut self, p: (f32, f32), c: &Config) -> Then {
        if self.row_at(p, c).is_none() {
            return Then::Stay;
        }
        self.hover(p, c);
        self.start()
    }

    /// The list moves by this many rows, under the pointer.
    pub fn scroll(&mut self, by: i32, lines: usize) {
        let most = self.len().saturating_sub(lines);
        self.top = self.top.saturating_add_signed(by as isize).min(most);
        self.at = self.at.clamp(self.top, self.top + lines.saturating_sub(1)).min(self.len().saturating_sub(1));
    }

    pub fn draw(&self, p: &mut Paper, c: &Config, uwc: Rgba, size: Rect) {
        let color = |n| c.colors.get(n, uwc);
        let (high, b, pad, font) = (row(c), c.border.ceil(), c.padding, c.font_size);
        p.fill(size, color(Color::Background));
        p.outline(size, c.border, color(Color::Line));
        let line = |i: usize| Rect::new(b, b + i as f32 * high + if i > 0 { b } else { 0.0 }, size.w - 2.0 * b, high);
        p.fill(Rect::new(0.0, b + high, size.w, c.border), color(Color::Line));

        // What is typed: its end, when it is longer than the line.
        let field = Rect::new(b + pad, b, size.w - 2.0 * (b + pad), high);
        let mut text = self.typed.as_str();
        while p.width(text, font) > field.w - 2.0 {
            text = &text[text.chars().next().map_or(0, char::len_utf8)..];
        }
        p.text(text, field, font, color(Color::Text));
        let end = field.x + p.width(text, font) + if text.is_empty() { 0.0 } else { 1.0 };
        p.fill(Rect::new(end, field.y + high * 0.25, 1.5, high * 0.5), color(Color::Text));

        for n in self.top..self.len().min(self.top + c.launcher.lines) {
            let (r, (name, what)) = (line(n - self.top + 1), self.row(n));
            if n == self.at {
                p.fill(r, color(Color::Accent));
            }
            let inside = Rect::new(r.x + pad, r.y, r.w - 2.0 * pad, r.h);
            let wide = p.width(name, font).min(inside.w);
            let chosen = c.colors.on(Color::Accent, uwc);
            p.text(name, Rect { w: wide, ..inside }, font, if n == self.at { chosen } else { color(Color::Text) });
            // What it is, on the right, if there is room for all of it.
            let about = p.width(what, font);
            if wide + 2.0 * pad + about <= inside.w && what != name {
                let quiet = if n == self.at { chosen } else { color(Color::Dim) };
                p.text(what, Rect { x: inside.x + inside.w - about, w: about, ..inside }, font, quiet);
            }
        }
        if self.len() == 0 {
            let r = line(1);
            p.text(t!("nothing found"), Rect::new(r.x + pad, r.y, r.w - 2.0 * pad, r.h), font, color(Color::Dim));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(l: &mut Launcher, key: Keysym, text: &str, ctrl: bool) -> Then {
        let e = KeyEvent { time: 0, raw_code: 0, keysym: key, utf8: Some(text.into()) };
        l.key(&e, Modifiers { ctrl, ..Default::default() }, 3)
    }

    #[test]
    fn keys() {
        let app = |n: usize| App { name: format!("App {n}"), id: n.to_string(), ..Default::default() };
        let mut l = Launcher::with((1..=5).map(app).collect(), Used::default());
        for _ in 0..3 {
            press(&mut l, Keysym::Down, "", false);
        }
        assert_eq!((l.chosen().unwrap(), l.names(3)), ("App 4", vec!["App 2", "App 3", "App 4"]));
        press(&mut l, Keysym::Down, "", false);
        press(&mut l, Keysym::Down, "", false);
        assert_eq!((l.at, l.top), (0, 0), "around");
        press(&mut l, Keysym::Up, "", false);
        assert_eq!((l.at, l.top), (4, 2));
        for c in ["a", " ", "3"] {
            press(&mut l, Keysym::a, c, false);
        }
        assert_eq!((l.typed.as_str(), l.names(3)), ("a 3", vec!["App 3"]));
        press(&mut l, Keysym::w, "\u{17}", true);
        assert_eq!((l.typed.as_str(), l.found.len()), ("a ", 5));
        press(&mut l, Keysym::u, "\u{15}", true);
        assert_eq!(l.typed, "");
        l.scroll(9, 3);
        assert_eq!((l.at, l.top), (2, 2));
        assert_eq!(press(&mut l, Keysym::Escape, "\u{1b}", false), Then::Close);
        press(&mut l, Keysym::x, "x", false);
        assert_eq!(press(&mut l, Keysym::Return, "\r", false), Then::Stay, "nothing found, nothing started");
    }

    #[test]
    fn windows_and_places_are_found() {
        let state: State = serde_json::from_str(
            r#"{"monitors": [{"name": "A", "tags": [{"n": 1, "active": true,
                    "bookmarks": [{"n": 3, "x": 0, "y": 0, "zoom": 1}]}]}],
                "windows": [{"id": 7, "title": "Inbox - mail", "app_id": "thunderbird", "tags": 2}, {"id": 8}],
                "zones": [{"name": "music", "tag": 3}]}"#,
        )
        .unwrap();
        let mut l = Launcher::with(places(&state, "A"), Used::default());
        assert_eq!(l.names(9), Vec::<&str>::new(), "not in the way of the applications");
        let mut typed = |text: &str| {
            press(&mut l, Keysym::u, "\u{15}", true);
            press(&mut l, Keysym::a, text, false);
            press(&mut l, Keysym::Return, "\r", false)
        };
        assert_eq!(typed("thunder"), Then::Uwc("focus 7".into()), "by its program");
        assert_eq!(typed("inbox"), Then::Uwc("focus 7".into()), "by its title");
        assert_eq!(typed("music"), Then::Uwc("zone goto music".into()));
        assert_eq!(typed("bookmark"), Then::Uwc("bookmark goto 3".into()));
    }

    #[test]
    fn what_was_written_down_is_found() {
        let mut l = Launcher::with(vec![jot("buy milk".into()), jot("call home".into())], Used::default());
        assert_eq!(l.names(9), Vec::<&str>::new());
        press(&mut l, Keysym::a, "note", false);
        assert_eq!(l.names(9).len(), 2, "all of them");
        press(&mut l, Keysym::u, "\u{15}", true);
        press(&mut l, Keysym::a, "milk", false);
        assert_eq!(press(&mut l, Keysym::Return, "\r", false), Then::Copy("buy milk".into()));
        assert_eq!(press(&mut l, Keysym::Delete, "\u{7f}", false), Then::Unjot("buy milk".into()));
        assert_eq!((l.names(9).len(), l.apps.len()), (0, 1));
        assert_eq!(press(&mut l, Keysym::Delete, "\u{7f}", false), Then::Stay, "nothing is chosen");
    }

    #[test]
    fn what_is_typed_can_be_something() {
        let mut l = Launcher::with(vec![App { name: "2+2 game".into(), ..Default::default() }], Used::default());
        let mut typed = |text: &str| {
            press(&mut l, Keysym::u, "\u{15}", true);
            press(&mut l, Keysym::a, text, false);
            let names = l.names(3).into_iter().map(String::from).collect::<Vec<_>>();
            (names, press(&mut l, Keysym::Return, "\r", false))
        };
        assert_eq!(typed("2+2"), (vec!["4".into(), "2+2 game".into()], Then::Copy("4".into())));
        assert_eq!(typed("> echo hi "), (vec!["echo hi".into()], Then::Run("echo hi".into())));
        assert_eq!(typed(">").1, Then::Stay);
        assert_eq!(typed("note buy milk "), (vec!["buy milk".into()], Then::Jot("buy milk".into())));
        assert_eq!(typed("notebook").1, Then::Stay);
        assert!(matches!(typed("timer 10m tea").1, Then::Ask(Request::Timer(Some(_)))));
        for (_, _, command) in OWN {
            assert!(Request::parse(command).is_ok(), "{command}");
        }
    }
}

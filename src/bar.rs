//! What is in the bar and where: everything in it is a piece of text with, maybe, a color behind it.

use std::collections::HashMap;
use std::sync::Arc;

use crate::battery::Battery;
use crate::config::{Color, Config, Item, Rgba};
use crate::controls::Level;
use crate::draw::{Fonts, Paper, Rect};
use crate::ipc::{Awake, Change, Request};
use crate::map;
use crate::media::{Do, Player};
use crate::shell::Click;
use crate::shot::Picture;
use crate::tray::Item as Program;
use crate::uwc::{Monitor, State};

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    /// A command for uwc.
    Uwc(String),
    /// One for a shell.
    Run(String),
    Canvas,
    Oblong(Request),
    /// To a program in the tray.
    Tray(Program, Click),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub text: String,
    /// In its place.
    pub picture: Option<Arc<Picture>>,
    /// Or a small map: the windows and what the screen shows, in px of the cell.
    pub map: Option<map::Small>,
    color: Color,
    background: Option<Color>,
    size: f32,
    padding: f32,
    /// It is as wide as is left: the title.
    gives: bool,
    /// Left click, right click, scroll up, scroll down.
    pub does: [Option<Action>; 4],
    pub at: Rect,
}

impl Cell {
    /// How wide and high its picture is.
    fn side(&self) -> f32 {
        (self.size * 1.4).round()
    }

    /// Where the pointer is on it, when all is moved by `shift`: what is at an end of the bar is there to the very end,
    /// for a pointer that is thrown into the corner.
    pub fn reach(&self, shift: f32, width: f32) -> Rect {
        let (left, right) = (self.at.x, self.at.x + self.at.w);
        let from = if left <= 0.0 { 0.0 } else { left + shift };
        let to = if right >= width { width } else { right + shift };
        Rect::new(from, self.at.y, to - from, self.at.h)
    }
}

/// All of a bar, to see whether it has to be drawn again.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Contents(pub Vec<Cell>);

pub fn time(format: &str) -> Result<String, String> {
    crate::words::time(format, &jiff::Zoned::now())
}

/// The clock shows seconds.
pub fn seconds(format: &str) -> bool {
    ["%S", "%T", "%c", "%r", "%X", "%s", "%f", "%N"].iter().any(|s| format.contains(s))
}

pub struct Facts<'a> {
    pub config: &'a Config,
    pub state: &'a State,
    /// What the commands of `custom` printed.
    pub custom: &'a HashMap<String, String>,
    pub broken: bool,
    /// And whether it is off.
    pub volume: Option<(f32, bool)>,
    /// How many notifications were missed, and whether it is quiet.
    pub notes: (usize, bool),
    pub tray: Vec<&'a Program>,
    /// What there is to say about them.
    pub network: String,
    pub bluetooth: String,
    pub media: Option<&'a Player>,
    /// Empty when there is none.
    pub timer: String,
    pub awake: String,
    pub game: bool,
    pub recording: String,
    /// What programs see, other than the one that makes the film oblong asked it for; and a window of it.
    pub sharing: (String, Option<u32>),
    pub battery: Option<Battery>,
}

impl Facts<'_> {
    fn cell(&self, item: &Item, text: String, does: [Option<Action>; 4]) -> Cell {
        let own = [&item.click, &item.right_click, &item.scroll_up, &item.scroll_down];
        let mut own = own.into_iter().map(|c| c.clone().map(Action::Run));
        Cell {
            text,
            picture: None,
            map: None,
            color: item.look.color.unwrap_or(Color::Text),
            background: item.look.background,
            size: item.look.size.unwrap_or(self.config.font_size),
            padding: item.look.padding.unwrap_or(self.config.padding),
            gives: false,
            does: does.map(|d| own.next().flatten().or(d)),
            at: Rect::default(),
        }
    }

    fn tags(&self, item: &Item, m: &Monitor) -> Vec<Cell> {
        let cell = |t: &crate::uwc::Tag| {
            let uwc = |c: String| Some(Action::Uwc(c));
            let does = [uwc(format!("view {}", t.n)), uwc(format!("toggleview {}", t.n)), None, None];
            let mut c = self.cell(item, t.label(), does);
            if t.urgent || t.active {
                c.background = Some(if t.active { Color::Accent } else { Color::Urgent });
            } else if !t.occupied {
                c.color = Color::Dim;
            }
            c
        };
        m.tags.iter().filter(|t| item.all || t.active || t.occupied).map(cell).collect()
    }

    fn tray(&self, item: &Item) -> Vec<Cell> {
        let cell = |p: &&Program| {
            let does = |c| Some(Action::Tray((*p).clone(), c));
            let does = [does(Click::Main), does(Click::Menu), does(Click::Scroll(-1)), does(Click::Scroll(1))];
            let mut c = self.cell(item, p.name.clone(), does);
            c.picture = p.picture.clone().filter(|_| item.pictures);
            if p.urgent {
                c.background = Some(Color::Accent);
            } else if item.look.color.is_none() {
                c.color = Color::Dim;
            }
            c
        };
        self.tray.iter().map(cell).collect()
    }

    fn cells(&self, name: &str, m: &Monitor) -> Vec<Cell> {
        let Some(item) = self.config.bar.items.get(name) else { return Vec::new() };
        let uwc = |c: &str| Some(Action::Uwc(c.into()));
        let (text, does) = match name {
            "tags" => return self.tags(item, m),
            "tray" => return self.tray(item),
            "network" => (self.network.clone(), [Some(Action::Oblong(Request::Network)), None, None, None]),
            "bluetooth" => (self.bluetooth.clone(), [Some(Action::Oblong(Request::Bluetooth)), None, None, None]),
            "title" => {
                let focused = self.state.windows.iter().find(|w| w.focused && w.monitor == m.name);
                (focused.map(crate::uwc::Window::name).unwrap_or_default(), [None, None, None, None])
            }
            "clock" => {
                (time(&item.format).unwrap_or_default(), [Some(Action::Oblong(Request::Calendar)), None, None, None])
            }
            "media" => {
                let Some(p) = self.media else { return Vec::new() };
                let does = |d| Some(Action::Oblong(Request::Media(d)));
                let does = [does(Do::Toggle), does(Do::Next), None, None];
                let color = if p.playing { Color::Text } else { Color::Dim };
                let color = item.look.color.unwrap_or(color);
                return vec![Cell { gives: true, color, ..self.cell(item, p.about(), does) }];
            }
            "timer" => (self.timer.clone(), [None, Some(Action::Oblong(Request::StopTimer)), None, None]),
            "awake" => {
                let off = Some(Action::Oblong(Request::Awake(Some(Awake::Off))));
                (self.awake.clone(), [off, None, None, None])
            }
            "game" => {
                let text = if self.game { t!("game").into() } else { String::new() };
                (text, [Some(Action::Oblong(Request::Game(Some(false)))), None, None, None])
            }
            "sharing" => {
                let (what, window) = &self.sharing;
                let to = window.and_then(|id| uwc(&format!("focus {id}")));
                let mut c = self.cell(item, t!("sharing {}", what), [to, None, None, None]);
                c.background = c.background.or(Some(Color::Urgent));
                return if what.is_empty() { Vec::new() } else { vec![c] };
            }
            "recording" => {
                let mut c = self.cell(
                    item,
                    self.recording.clone(),
                    [Some(Action::Oblong(Request::Record(None))), None, None, None],
                );
                c.background = c.background.or(Some(Color::Urgent));
                return if c.text.is_empty() { Vec::new() } else { vec![c] };
            }
            "caps-lock" => (
                if self.state.keyboard_layout.caps_lock { t!("caps").into() } else { String::new() },
                [None, None, None, None],
            ),
            "battery" => {
                let Some(b) = self.battery else { return Vec::new() };
                let text = t!("bat {}%{}", b.full, if b.plugged && b.full < 100 { "+" } else { "" });
                let mut c = self.cell(item, text, [None, None, None, None]);
                if b.full <= item.low && !b.plugged {
                    c.background = c.background.or(Some(Color::Urgent));
                }
                return vec![c];
            }
            "canvas" => {
                let Some(small) = map::small(self.state, m, (self.config.bar.height - 8.0).max(8.0).round()) else {
                    return Vec::new();
                };
                let does = [Some(Action::Canvas), uwc("overview"), None, None];
                return vec![Cell { map: Some(small), ..self.cell(item, String::new(), does) }];
            }
            "zoom" => {
                let percent = (m.viewport.zoom * 100.0).round();
                let text = if percent == 100.0 { String::new() } else { format!("{percent}%") };
                (text, [Some(Action::Canvas), uwc("zoom 1"), None, None])
            }
            "layout" => {
                let tiling = m.tags.iter().find(|t| t.active).and_then(|t| t.tiling.as_ref());
                (tiling.map(|t| t.layout.clone()).unwrap_or_default(), [uwc("tile cycle"), uwc("tile off"), None, None])
            }
            "keyboard" => {
                let k = &self.state.keyboard_layout;
                let text = if k.count > 1 { k.name.clone() } else { String::new() };
                (text, [uwc("layout next"), None, None, None])
            }
            "notifications" => {
                let text = match self.notes {
                    (0, false) => String::new(),
                    (0, true) => t!("quiet").into(),
                    (n, false) => t!("{} missed", n),
                    (n, true) => t!("quiet, {} missed", n),
                };
                let does = |r| Some(Action::Oblong(r));
                (text, [does(Request::Notifications), does(Request::Quiet(None)), None, None])
            }
            "volume" => {
                let text = match self.volume {
                    Some((_, true)) => t!("muted").into(),
                    Some((v, false)) => t!("vol {}%", (v * 100.0).round()),
                    None => String::new(),
                };
                let step = self.config.controls.step;
                let volume = |c| Some(Action::Oblong(Request::Level(Level::Volume, c)));
                let panel = Some(Action::Oblong(Request::Controls));
                (text, [panel, volume(Change::Mute(None)), volume(Change::By(step)), volume(Change::By(-step))])
            }
            _ => {
                let own = crate::stats::ITEMS.contains(&name) && item.run.is_none();
                let list = own.then_some(Action::Oblong(Request::Tasks { by_memory: name == "memory" }));
                (self.custom.get(name).cloned().unwrap_or_default(), [list, None, None, None])
            }
        };
        if text.is_empty() {
            return Vec::new();
        }
        vec![Cell { gives: name == "title", ..self.cell(item, text, does) }]
    }

    pub fn contents(&self, m: &Monitor, width: f32, scale: f32, fonts: &mut Fonts) -> Contents {
        let bar = &self.config.bar;
        let all = |names: &[String]| names.iter().flat_map(|n| self.cells(n, m)).collect::<Vec<_>>();
        let mut parts = [all(&bar.left), all(&bar.center), all(&bar.right)];
        if self.broken {
            let mut c = self.cell(&Item::default(), t!("config error").into(), [None, None, None, None]);
            c.background = Some(Color::Urgent);
            parts[0].insert(0, c);
        }
        for c in parts.iter_mut().flatten() {
            let w = match (&c.picture, &c.map) {
                (Some(_), _) => c.side(),
                (None, Some(small)) => small.size.0,
                (None, None) => fonts.width(&c.text, c.size, scale),
            };
            c.at = Rect::new(0.0, 0.0, (w + 2.0 * c.padding).ceil(), bar.height);
        }
        place(&mut parts, width);
        Contents(parts.into_iter().flatten().filter(|c| c.at.w > 0.0).collect())
    }
}

/// Left, right, and what is in the center in the middle of the screen, or next to what is in its way.
fn place(parts: &mut [Vec<Cell>; 3], width: f32) {
    let wide = |cells: &[Cell]| cells.iter().map(|c| c.at.w).sum::<f32>();
    let [left, center, right] = parts;
    // The middle is only its own as far as the sides, without what gives way, leave it.
    let fixed = |cells: &[Cell]| cells.iter().filter(|c| !c.gives).map(|c| c.at.w).sum::<f32>();
    let c = wide(center).min(width);
    let start = ((width - c) / 2.0).min(width - fixed(right) - c).max(fixed(left)).round();
    let room = [
        if center.is_empty() { width - fixed(right) } else { start },
        c,
        if center.is_empty() { width - fixed(left) } else { width - start - c },
    ];
    for (cells, room) in [&mut *left, &mut *center, &mut *right].into_iter().zip(room) {
        let mut over = (wide(cells) - room).max(0.0);
        for c in cells.iter_mut().filter(|c| c.gives) {
            let less = over.min(c.at.w);
            c.at.w -= less;
            over -= less;
            // Not enough for a letter.
            if c.at.w < 2.0 * c.padding + c.size {
                c.at.w = 0.0;
            }
        }
    }
    let from = [0.0, start, width - wide(right)];
    for (cells, mut x) in [left, center, right].into_iter().zip(from) {
        for c in cells {
            c.at.x = x.floor();
            x += c.at.w;
        }
    }
}

pub fn draw(
    p: &mut Paper,
    contents: &Contents,
    config: &Config,
    uwc: Rgba,
    size: Rect,
    shift: f32,
    on: Option<(f32, f32)>,
) {
    let color = |c| config.colors.get(c, uwc);
    p.fill(size, color(Color::Background));
    let border = config.border.min(size.h);
    let y = if config.bar.bottom { 0.0 } else { size.h - border };
    if border > 0.0 {
        p.fill(Rect::new(0.0, y, size.w, border), color(Color::Line));
    }
    for c in &contents.0 {
        let at = Rect { x: c.at.x + shift, ..c.at };
        let hover = on.is_some_and(|p| c.reach(shift, size.w).has(p)) && c.does.iter().any(Option::is_some);
        let back = c.background.or(hover.then_some(Color::Line));
        if let Some(b) = back {
            p.fill(at, color(b));
        }
        let look = match (c.color, c.background) {
            (Color::Text | Color::Dim, Some(b)) => config.colors.on(b, uwc),
            (c, _) => color(c),
        };
        if let Some(i) = &c.picture {
            let (s, behind) = (c.side(), color(back.unwrap_or(Color::Background)));
            p.icon(i, Rect::new(at.x + c.padding, at.y + ((at.h - s) / 2.0).round(), s, s), behind, look);
            continue;
        }
        if let Some(small) = &c.map {
            let (x, y) = (at.x + c.padding, at.y + ((at.h - small.size.1) / 2.0).round());
            let line = config.border.max(1.0);
            let on = |r: &Rect| Rect::new(x + r.x, y + r.y, r.w, r.h);
            for (r, focused) in &small.windows {
                p.fill(on(r), color(if *focused { Color::Accent } else { Color::Dim }));
            }
            p.outline(on(&small.screen), line, look);
            continue;
        }
        p.text(&c.text, Rect::new(at.x + c.padding, at.y, at.w - 2.0 * c.padding, at.h), c.size, look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(text: &str) -> (Config, State) {
        let config = Config::default().with(text).unwrap();
        let state = r#"{"selmon": "A", "keyboard_layout": {"name": "English (US)", "count": 1},
            "monitors": [{"name": "A", "viewport": {"x": 0, "y": 0, "zoom": 0.5}, "tags": [
                {"n": 1, "active": true, "occupied": true}, {"n": 2, "name": "web", "occupied": true},
                {"n": 3}, {"n": 4, "occupied": true, "urgent": true}]}],
            "windows": [{"title": "A very long title that goes on and on and on and on and on and on\nand on",
                "monitor": "A", "focused": true}]}"#;
        (config, serde_json::from_str(state).unwrap())
    }

    fn contents(text: &str, width: f32) -> Vec<Cell> {
        let (config, state) = facts(text);
        let f = Facts {
            config: &config,
            state: &state,
            custom: &HashMap::from([("me".into(), "hi".into())]),
            broken: false,
            notes: (3, text.contains("quiet")),
            volume: Some((0.4, text.contains("quiet"))),
            tray: Vec::new(),
            network: String::new(),
            bluetooth: String::new(),
            media: None,
            timer: String::new(),
            awake: String::new(),
            game: false,
            recording: String::new(),
            sharing: (String::new(), None),
            battery: None,
        };
        f.contents(&state.monitors[0], width, 1.0, &mut Fonts::new()).0
    }

    #[test]
    fn shows_what_there_is() {
        let texts = |c: &[Cell]| c.iter().map(|c| c.text.clone()).collect::<Vec<_>>();
        let c = contents(
            r#"bar { center; right "zoom" "layout" "keyboard" "notifications" "volume" "me"; custom "me" run="x"; }"#,
            2000.0,
        );
        assert_eq!(texts(&c), ["1", "web", "4", c[3].text.as_str(), "50%", "3 missed", "vol 40%", "hi"]);
        assert!(c[3].text.ends_with("on and on"), "without its new line");
        assert_eq!((c[0].background, c[2].background), (Some(Color::Accent), Some(Color::Urgent)));
        assert_eq!(c[1].does[0], Some(Action::Uwc("view 2".into())));
        assert_eq!(
            texts(&contents("bar { left \"tags\"; center; right; tags show=\"all\"; }", 900.0)),
            ["1", "web", "3", "4"]
        );
        let own = contents("bar { right \"zoom\"; zoom click=\"mine\"; }", 2000.0);
        assert_eq!(
            own.last().unwrap().does[..2],
            [Some(Action::Run("mine".into())), Some(Action::Uwc("zoom 1".into()))]
        );
    }

    #[test]
    fn nothing_overlaps() {
        for width in [120.0, 300.0, 500.0, 900.0, 3840.0] {
            let c = contents("", width);
            for (a, b) in c.iter().zip(&c[1..]).filter(|_| width >= 500.0) {
                assert!(a.at.x + a.at.w <= b.at.x + 1.0, "{width}: {a:?} {b:?}");
            }
            if width > 800.0 {
                let clock = c.iter().find(|c| c.text.contains(':')).unwrap();
                assert!((clock.at.x + clock.at.w / 2.0 - width / 2.0).abs() <= 1.0, "in the middle");
            }
        }
    }

    #[test]
    fn the_corners_belong_to_what_is_there() {
        let c = contents(r#"bar { left "tags"; center; right "clock"; }"#, 1000.0);
        let at = |x: f32, shift: f32| c.iter().position(|c| c.reach(shift, 1000.0).has((x, 5.0)));
        let last = Some(c.len() - 1);
        for shift in [-4.0, 0.0, 4.0] {
            assert_eq!((at(0.0, shift), at(999.5, shift)), (Some(0), last), "{shift}");
            // Between two there is no gap, and nothing is of both.
            let edge = c[1].at.x + shift;
            assert_eq!((at(edge - 0.5, shift), at(edge + 0.5, shift)), (Some(0), Some(1)));
        }
    }

    #[test]
    fn a_clock_with_seconds() {
        assert!(seconds("%H:%M:%S") && !seconds("%H:%M"));
    }
}

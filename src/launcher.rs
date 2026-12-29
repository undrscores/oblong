//! The launcher: a line to type in, and the applications that fit below it.

use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

use crate::apps::{self, App, Used};
use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};

pub struct Launcher {
    apps: Vec<App>,
    used: Used,
    pub typed: String,
    found: Vec<usize>,
    /// Which of them is chosen, and which is the first that shows.
    at: usize,
    top: usize,
}

/// What a key or a click comes to.
#[derive(PartialEq, Debug)]
pub enum Then {
    Stay,
    Close,
    Start(App),
}

fn row(c: &Config) -> f32 {
    (c.font_size * 2.0).round()
}

pub fn size(c: &Config) -> (u32, u32) {
    let lines = c.launcher.lines as f32 + 1.0;
    (c.launcher.width as u32, (lines * row(c) + 3.0 * c.border.ceil()) as u32)
}

impl Launcher {
    pub fn new() -> Self {
        Self::with(apps::all(), Used::read())
    }

    fn with(apps: Vec<App>, used: Used) -> Self {
        let mut l = Self { apps, used, typed: String::new(), found: Vec::new(), at: 0, top: 0 };
        l.search();
        l
    }

    fn search(&mut self) {
        self.found = apps::search(&self.apps, &self.used, &self.typed);
        (self.at, self.top) = (0, 0);
    }

    /// The names that show, for `oblong state`.
    pub fn names(&self, lines: usize) -> Vec<&str> {
        self.found.iter().skip(self.top).take(lines).map(|i| self.apps[*i].name.as_str()).collect()
    }

    pub fn chosen(&self) -> Option<&App> {
        self.found.get(self.at).map(|i| &self.apps[*i])
    }

    fn go(&mut self, to: usize, lines: usize) {
        self.at = to.min(self.found.len().saturating_sub(1));
        self.top = self.top.clamp((self.at + 1).saturating_sub(lines), self.at);
    }

    fn start(&mut self) -> Then {
        let Some(app) = self.chosen().cloned() else { return Then::Stay };
        self.used.started(&app.id);
        Then::Start(app)
    }

    pub fn key(&mut self, e: &KeyEvent, held: Modifiers, lines: usize) -> Then {
        let last = self.found.len().saturating_sub(1);
        match e.keysym {
            Keysym::Escape => return Then::Close,
            Keysym::Return | Keysym::KP_Enter => return self.start(),
            Keysym::Up | Keysym::ISO_Left_Tab => self.go(if self.at == 0 { last } else { self.at - 1 }, lines),
            Keysym::Down | Keysym::Tab => self.go(if self.at == last { 0 } else { self.at + 1 }, lines),
            Keysym::Page_Up => self.go(self.at.saturating_sub(lines), lines),
            Keysym::Page_Down => self.go(self.at + lines, lines),
            Keysym::Home => self.go(0, lines),
            Keysym::End => self.go(last, lines),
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
            Keysym::c | Keysym::g if held.ctrl => return Then::Close,
            Keysym::p | Keysym::k if held.ctrl => self.go(self.at.saturating_sub(1), lines),
            Keysym::n | Keysym::j if held.ctrl => self.go(self.at + 1, lines),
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
        (y >= 0.0 && i < self.found.len() && i < self.top + c.launcher.lines).then_some(i)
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
        let most = self.found.len().saturating_sub(lines);
        self.top = self.top.saturating_add_signed(by as isize).min(most);
        self.at = self.at.clamp(self.top, self.top + lines.saturating_sub(1)).min(self.found.len().saturating_sub(1));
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

        for (n, i) in self.found.iter().enumerate().skip(self.top).take(c.launcher.lines) {
            let (r, app) = (line(n - self.top + 1), &self.apps[*i]);
            if n == self.at {
                p.fill(r, color(Color::Accent));
            }
            let inside = Rect::new(r.x + pad, r.y, r.w - 2.0 * pad, r.h);
            let name = p.width(&app.name, font).min(inside.w);
            p.text(&app.name, Rect { w: name, ..inside }, font, color(Color::Text));
            // What it is, on the right, if there is room for all of it.
            let about = p.width(&app.about, font);
            if name + 2.0 * pad + about <= inside.w && app.about != app.name {
                let quiet = if n == self.at { Color::Text } else { Color::Dim };
                p.text(&app.about, Rect { x: inside.x + inside.w - about, w: about, ..inside }, font, color(quiet));
            }
        }
        if self.found.is_empty() {
            let r = line(1);
            p.text("nothing found", Rect::new(r.x + pad, r.y, r.w - 2.0 * pad, r.h), font, color(Color::Dim));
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
        assert_eq!((l.chosen().unwrap().name.as_str(), l.names(3)), ("App 4", vec!["App 2", "App 3", "App 4"]));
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
}

//! A panel with a list: the tray and its menus, networks, Bluetooth. What is in it is made in shell/lists.rs; here is
//! where it lies and how it looks.

use std::sync::Arc;

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};
use crate::entry::Look;
use crate::shot::Picture;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Row {
    pub text: String,
    /// At the other end.
    pub right: String,
    /// It is on or off.
    pub mark: Option<bool>,
    /// It matters less, or cannot be chosen now.
    pub dim: bool,
    /// Only a line between others, or with a text what those below it are about.
    pub line: bool,
    /// Before the text.
    pub icon: Option<Arc<Picture>>,
    /// Instead of the text, and larger.
    pub picture: Option<Arc<Picture>>,
}

impl Row {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    pub fn line() -> Self {
        Self { line: true, ..Self::default() }
    }
}

/// All of a list.
#[derive(Clone, Default)]
pub struct View {
    pub title: String,
    /// In its place, when something is typed.
    pub typed: Option<String>,
    /// At the other end of it: a key that is not easily guessed.
    pub hint: String,
    pub rows: Vec<Row>,
    /// Below it, and whether that is bad.
    pub note: Option<(String, bool)>,
    /// Half as wide again as others.
    pub wide: bool,
    /// Something is typed below it; with what to say while that is empty.
    pub entry: Option<(Look, String)>,
}

fn high(c: &Config) -> f32 {
    (c.font_size * 2.2).round()
}

impl View {
    fn row_high(&self, i: usize, c: &Config) -> f32 {
        if self.rows[i].line && self.rows[i].text.is_empty() {
            (c.font_size * 0.7).round()
        } else if let Some(p) = &self.rows[i].picture {
            (p.h as f32 + 2.0 * c.padding).clamp(high(c), 3.0 * high(c))
        } else {
            high(c)
        }
    }

    /// How much of the list there is room for.
    fn room(&self, c: &Config) -> f32 {
        let all: f32 = (0..self.rows.len()).map(|i| self.row_high(i, c)).sum();
        all.min(c.lists.lines as f32 * high(c))
    }

    /// What is above the rows, and below them.
    fn edges(&self, c: &Config) -> (f32, f32) {
        let b = c.border.ceil();
        let below =
            high(c) * (2.0 * f32::from(u8::from(self.entry.is_some())) + f32::from(u8::from(self.note.is_some())));
        (b + if self.title.is_empty() { 0.0 } else { high(c) }, b + below)
    }

    fn width(&self, c: &Config) -> f32 {
        if self.wide {
            (c.lists.width * 1.5).round()
        } else {
            c.lists.width
        }
    }

    pub fn size(&self, c: &Config) -> (u32, u32) {
        let (above, below) = self.edges(c);
        (self.width(c) as u32, (above + self.room(c) + below).ceil() as u32)
    }

    /// Where the rows are that show when the first of them is `from`.
    fn places(&self, from: usize, c: &Config) -> Vec<(usize, Rect)> {
        let (b, above) = (c.border.ceil(), self.edges(c).0);
        let (mut y, end) = (above, above + self.room(c) + 0.5);
        let mut all = Vec::new();
        for i in from..self.rows.len() {
            let h = self.row_high(i, c);
            if y + h > end {
                break;
            }
            all.push((i, Rect::new(b, y, self.width(c) - 2.0 * b, h)));
            y += h;
        }
        all
    }

    pub fn at(&self, p: (f32, f32), from: usize, c: &Config) -> Option<usize> {
        self.places(from, c).iter().find(|(i, r)| r.has(p) && !self.rows[*i].line).map(|p| p.0)
    }

    /// The first row that has to show for `at` to show, when it was `from`.
    pub fn from(&self, from: usize, at: usize, c: &Config) -> usize {
        let mut from = from.min(at).min(self.rows.len().saturating_sub(1));
        let shows = |from: usize| self.places(from, c).last().map(|p| p.0);
        while from < at && shows(from).is_some_and(|last| last < at) {
            from += 1;
        }
        // (No room is left empty when there are fewer than before.)
        while from > 0 && shows(from - 1) == Some(self.rows.len() - 1) {
            from -= 1;
        }
        from
    }

    /// From `at`, the next one that is no line, `by` 1 or -1; around the ends.
    pub fn step(&self, at: usize, by: i32) -> usize {
        let n = self.rows.len();
        let next = |i: usize| (i as i32 + by).rem_euclid(n.max(1) as i32) as usize;
        std::iter::successors(Some(next(at)), |i| Some(next(*i))).take(n).find(|i| !self.rows[*i].line).unwrap_or(0)
    }

    pub fn draw(&self, p: &mut Paper, (from, at): (usize, usize), c: &Config, uwc: Rgba, size: Rect) {
        let color = |n| c.colors.get(n, uwc);
        let (font, pad, b) = (c.font_size, c.padding, c.border.ceil());
        p.fill(size, color(Color::Background));
        let wide = Rect::new(b + pad, b, size.w - 2.0 * (b + pad), high(c));
        if !self.title.is_empty() {
            let typed = self.typed.as_ref().filter(|t| !t.is_empty());
            let (text, look) = typed.map_or((&self.title, Color::Dim), |t| (t, Color::Text));
            p.text(text, wide, font, color(look));
            if self.typed.is_some() {
                let x = if typed.is_some() { p.width(text, font) + 1.0 } else { -3.0 };
                p.fill(
                    Rect::new(wide.x + x, wide.y + (wide.h - font * 1.3) / 2.0, 1.0, font * 1.3),
                    color(Color::Accent),
                );
            }
            let w = p.width(&self.hint, font) + 1.0;
            p.text(&self.hint, Rect { x: wide.x + wide.w - w, w, ..wide }, font, color(Color::Dim));
        }
        let places = self.places(from, c);
        let icons = self.rows.iter().any(|r| r.icon.is_some());
        let marks = self.rows.iter().any(|r| r.mark.is_some());
        for (i, r) in &places {
            let row = &self.rows[*i];
            if row.line && !row.text.is_empty() {
                let r = Rect::new(r.x + pad, r.y, r.w - 2.0 * pad, r.h);
                p.text(&row.text, r, font, color(Color::Dim));
                p.fill(Rect::new(r.x, r.y + r.h - 1.0, r.w, 1.0), color(Color::Line));
                continue;
            }
            if row.line {
                p.fill(Rect::new(r.x, (r.y + r.h / 2.0).floor(), r.w, 1.0), color(Color::Line));
                continue;
            }
            let chosen = *i == at;
            if chosen {
                p.fill(*r, color(Color::Line));
            }
            let mut inside = Rect::new(r.x + pad, r.y, r.w - 2.0 * pad, r.h);
            if marks {
                if let Some(on) = row.mark {
                    p.mark(inside, font, on, c, uwc);
                }
                let over = (font * 0.6).round() + pad;
                (inside.x, inside.w) = (inside.x + over, inside.w - over);
            }
            if icons {
                let side = (font * 1.5).round();
                if let Some(i) = &row.icon {
                    let at = Rect::new(inside.x, inside.y + ((inside.h - side) / 2.0).round(), side, side);
                    p.icon(i, at, color(if chosen { Color::Line } else { Color::Background }), color(Color::Text));
                }
                (inside.x, inside.w) = (inside.x + side + pad, inside.w - side - pad);
            }
            let w = if row.right.is_empty() { 0.0 } else { p.width(&row.right, font) + 1.0 };
            p.text(&row.right, Rect { x: inside.x + inside.w - w, w, ..inside }, font, color(Color::Dim));
            let left = Rect { w: (inside.w - w - if w > 0.0 { pad } else { 0.0 }).max(0.0), ..inside };
            if let Some(pic) = &row.picture {
                let h = (left.h - pad).min(pic.h as f32 / p.scale());
                let w = h * pic.w as f32 / pic.h.max(1) as f32;
                let at = Rect::new(left.x, left.y + (left.h - h) / 2.0, w, h);
                p.image(pic, at, at);
                p.outline(at, 1.0, color(Color::Line));
                continue;
            }
            p.text(&row.text, left, font, color(if row.dim { Color::Dim } else { Color::Text }));
        }
        // More than shows: where in all of it this is.
        if places.len() < self.rows.len() {
            let (above, room, n) = (self.edges(c).0, self.room(c), self.rows.len() as f32);
            let h = room * places.len() as f32 / n;
            p.fill(Rect::new(size.w - b - 2.0, above + room * from as f32 / n, 2.0, h), color(Color::Dim));
        }
        let mut y = self.edges(c).0 + self.room(c);
        if let Some((look, hint)) = &self.entry {
            p.fill(Rect::new(b, y, size.w - 2.0 * b, 1.0), color(Color::Line));
            look.draw(p, Rect { y, h: 2.0 * high(c), ..wide }, hint, c, uwc);
            y += 2.0 * high(c);
        }
        if let Some((text, bad)) = &self.note {
            p.text(text, Rect { y, ..wide }, font, color(if *bad { Color::Urgent } else { Color::Text }));
        }
        p.outline(size, c.border, color(Color::Line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_scrolls() {
        let mut c = Config::default();
        c.lists.lines = 4;
        let rows = (0..10).map(|i| if i == 2 { Row::line() } else { Row::new(format!("{i}")) }).collect();
        let v = View { title: "Ten".into(), rows, ..View::default() };
        let (_, h) = v.size(&c);
        assert_eq!(h as f32, 2.0 + 5.0 * high(&c));
        assert_eq!((v.at((20.0, 5.0), 0, &c), v.at((20.0, high(&c) + 5.0), 0, &c)), (None, Some(0)));
        assert_eq!((v.step(1, 1), v.step(3, -1), v.step(0, -1), v.step(9, 1)), (3, 1, 9, 0), "not on the line");
        assert_eq!((v.from(0, 1, &c), v.from(0, 9, &c), v.from(8, 9, &c), v.from(5, 3, &c)), (0, 6, 6, 3));
        assert_eq!(v.places(6, &c).last().unwrap().0, 9);
        let head = Row { text: "About".into(), ..Row::line() };
        let v = View { rows: vec![head, Row::new("a")], wide: true, ..View::default() };
        assert_eq!((v.step(0, 1), v.step(1, 1), v.size(&c)), (1, 1, (540, (2.0 + 2.0 * high(&c)) as u32)));
        let empty = View::default();
        assert_eq!((empty.step(0, 1), empty.from(3, 0, &c), empty.at((5.0, 5.0), 0, &c)), (0, 0, None));
    }
}

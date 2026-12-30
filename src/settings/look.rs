//! How the settings window looks, and what is where in it.

use super::model::{self, App, Item, Kind, PAGES};
use super::{Row, Settings};
use crate::config::{rgba, Color, Rgba};
use crate::draw::{Paper, Rect};
use crate::words;

/// What the pointer is on. Rows are counted as they are in `Settings::rows`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Page(usize),
    /// The place of an item among the items that show, and whether it is its value.
    Item(usize, bool),
    Less,
    More,
    Choice(usize),
    Default,
    Nothing,
}

/// The parts of the window.
pub struct Parts {
    side: Rect,
    search: Rect,
    rows: Rect,
    help: Rect,
    high: f32,
    pad: f32,
}

/// How many lines the text about a setting has at most.
const TEXT: usize = 3;

impl Settings {
    fn parts(&self, size: (f32, f32)) -> Parts {
        let (font, pad) = (self.config.font_size, self.config.padding.max(4.0));
        let high = (font * 2.0).round();
        let side = (font * 12.0).round().min(size.0 / 3.0);
        let help = ((TEXT as f32 + 2.0) * font * 1.5 + 2.0 * pad).round();
        let right = size.0 - side - 1.0;
        Parts {
            side: Rect::new(0.0, 0.0, side, size.1),
            search: Rect::new(side + 1.0, 0.0, right, high + pad),
            rows: Rect::new(side + 1.0, high + pad + 1.0, right, (size.1 - high - pad - help - 2.0).max(high)),
            help: Rect::new(side + 1.0, size.1 - help, right, help),
            high,
            pad,
        }
    }

    fn lines(&self, p: &Parts) -> usize {
        ((p.rows.h / p.high) as usize).max(1)
    }

    /// The chosen row is in view, and so is the heading above it.
    pub fn follow(&mut self, size: (f32, f32)) {
        let (rows, lines) = (self.rows(), self.lines(&self.parts(size)));
        let at = place(&rows, self.at);
        let head = if at > 0 && matches!(rows[at - 1], Row::Head(_)) { at - 1 } else { at };
        self.top = self.top.clamp((at + 1).saturating_sub(lines), head.max((at + 1).saturating_sub(lines)));
        self.top = self.top.min(rows.len().saturating_sub(lines));
    }

    pub fn scroll(&mut self, by: i32, size: (f32, f32)) {
        if self.choice.is_some() {
            return;
        }
        let most = self.rows().len().saturating_sub(self.lines(&self.parts(size)));
        self.top = self.top.saturating_add_signed(by as isize).min(most);
    }

    fn row(p: &Parts, n: usize) -> Rect {
        Rect::new(p.rows.x, p.rows.y + n as f32 * p.high, p.rows.w, p.high)
    }

    /// Where the values begin.
    fn value(p: &Parts, r: Rect) -> Rect {
        let w = (r.w * 0.45).round();
        Rect::new(r.x + r.w - w, r.y, w - p.pad, r.h)
    }

    /// The little `-` and `+` of the chosen number.
    fn buttons(p: &Parts, r: Rect) -> [Rect; 2] {
        let v = Self::value(p, r);
        let more = Rect::new(v.x + v.w - p.high, r.y, p.high, r.h);
        [Rect { x: more.x - p.high, ..more }, more]
    }

    /// The choices that are open: all of them together, and the first that shows.
    fn open_choices(&self, p: &Parts) -> Option<(Rect, usize)> {
        let (words, chosen) = self.choices()?;
        let r = Self::row(p, place(&self.rows(), self.at).checked_sub(self.top)?);
        let most = (self.lines(p).saturating_sub(1)).clamp(1, words.len());
        let v = Self::value(p, r);
        let h = most as f32 * p.high + 2.0;
        // (Below it, or as far up as it has to be.)
        let y = (r.y + r.h).min(p.rows.y + p.rows.h - h).max(p.rows.y);
        let first = (chosen + 1).saturating_sub(most);
        Some((Rect::new(v.x - p.pad, y, v.w + p.pad, h), first))
    }

    pub fn hit(&self, at: (f32, f32), size: (f32, f32)) -> Hit {
        let p = self.parts(size);
        if let Some((all, first)) = self.open_choices(&p) {
            let n = first + ((at.1 - all.y - 1.0) / p.high).max(0.0) as usize;
            let last = self.choices().map_or(0, |c| c.0.len()).saturating_sub(1);
            return if all.has(at) { Hit::Choice(n.min(last)) } else { Hit::Nothing };
        }
        if p.side.has(at) {
            let n = ((at.1 - p.pad / 2.0) / p.high).max(0.0) as usize;
            return if n < PAGES.len() { Hit::Page(n) } else { Hit::Nothing };
        }
        if p.help.has(at) {
            return if at.1 > p.help.y + p.help.h - p.high - p.pad { Hit::Default } else { Hit::Nothing };
        }
        if !p.rows.has(at) {
            return Hit::Nothing;
        }
        let line = ((at.1 - p.rows.y) / p.high) as usize;
        let rows = self.rows();
        let n = self.top + line;
        if line >= self.lines(&p) || !matches!(rows.get(n), Some(Row::Item(_))) {
            return Hit::Nothing;
        }
        let i = rows[..n].iter().filter(|r| matches!(r, Row::Item(_))).count();
        let r = Self::row(&p, line);
        if i == self.at && self.field.is_none() && self.steps() {
            let [less, more] = Self::buttons(&p, r);
            if less.has(at) {
                return Hit::Less;
            } else if more.has(at) {
                return Hit::More;
            }
        }
        Hit::Item(i, Self::value(&p, r).has(at))
    }

    /// The chosen one has a `-` and a `+`.
    fn steps(&self) -> bool {
        self.chosen().is_some_and(|i| matches!(i.kind, Kind::Number { .. } | Kind::Time { .. }))
    }

    pub fn click(&mut self, at: (f32, f32), size: (f32, f32)) {
        let hit = self.hit(at, size);
        if let (Hit::Choice(n), Some((words, _))) = (hit, self.choices()) {
            let word = words[n].clone();
            self.choice = None;
            return self.put(word);
        }
        if self.choice.take().is_some() {
            return;
        }
        if self.catch.take().is_some() {
            self.note = None;
        }
        match hit {
            Hit::Page(n) => self.open_page(n),
            Hit::Less => self.change(-1.0),
            Hit::More => self.change(1.0),
            Hit::Default if self.confirm.is_some() => self.confirmed(true),
            Hit::Default if self.chosen().is_some_and(Item::changed) => self.reset(),
            Hit::Item(i, value) => {
                let again = i == self.at;
                if !again {
                    self.go(i);
                } else if self.field.is_some() {
                    return;
                }
                // (A number has its buttons first, and is typed with one more click.)
                if value && (again || !self.steps()) {
                    self.act();
                }
            }
            Hit::Default | Hit::Choice(_) | Hit::Nothing => (),
        }
    }

    /// What can be done with the chosen one, in a line.
    fn hint(&self) -> String {
        if self.confirm.is_some() {
            return t!("Enter: keep it   Escape: back").into();
        }
        if self.catch.is_some() {
            return String::new();
        }
        if self.field.is_some() {
            return t!("Enter: done   Escape: as it was").into();
        }
        let Some(i) = self.chosen() else { return t!("Escape: show everything again").into() };
        let what = match i.kind {
            _ if self.choice.is_some() => t!("Enter: this one   Escape: as it was"),
            Kind::Flag => t!("Enter: on or off"),
            Kind::Number { .. } | Kind::Time { .. } => t!("Left, Right: less, more   Enter: type it"),
            Kind::Words(_) => t!("Left, Right: another   Enter: all of them"),
            Kind::Color | Kind::Text | Kind::List => t!("Enter: type it"),
            Kind::Key(_) => t!("Enter: another key"),
            Kind::Command => return t!("Enter: type the command").into(),
        };
        if self.choice.is_some() || !i.changed() {
            return what.into();
        }
        if matches!(i.kind, Kind::Key(_)) && i.default.is_empty() {
            return format!("{what}   {}", t!("Delete: take it away"));
        }
        let back = i.default.clone();
        let back = if back.is_empty() || back == "\"\"" { t!("nothing").into() } else { i.show(&back) };
        format!("{what}   {}", t!("Delete: back to {}", back))
    }

    /// The color that a value is, if it is one.
    fn swatch(&self, i: &Item) -> Option<Rgba> {
        let name = model::plain(&i.value);
        (i.kind == Kind::Color).then(|| if name == "uwc" { Some(self.accent) } else { rgba(&name) })?
    }

    pub fn draw(&self, p: &mut Paper, size: (f32, f32)) {
        let color = |c| self.config.colors.get(c, self.accent);
        let (back, text, dim, line) =
            (color(Color::Background), color(Color::Text), color(Color::Dim), color(Color::Line));
        let (accent, font) = (color(Color::Accent), self.config.font_size);
        let all = self.parts(size);
        let (high, pad) = (all.high, all.pad);
        p.fill(Rect::new(0.0, 0.0, size.0, size.1), back);

        let searching = !self.search.text.is_empty();
        for (n, name) in PAGES.iter().enumerate() {
            let r = Rect::new(0.0, pad / 2.0 + n as f32 * high, all.side.w, high);
            let here = n == self.page && !searching;
            if here {
                p.fill(r, line);
                p.fill(Rect { w: 3.0, ..r }, accent);
            }
            p.text(
                words::get(name),
                Rect::new(pad + 3.0, r.y, r.w - 2.0 * pad, high),
                font,
                if here { text } else { dim },
            );
        }
        p.fill(Rect::new(all.side.w, 0.0, 1.0, size.1), line);

        let s = Rect::new(all.search.x + pad + 3.0, all.search.y, all.search.w - 2.0 * pad, all.search.h);
        if searching {
            self.typing(p, &self.search, s, self.field.is_none());
        } else {
            p.text(t!("Type to search everything"), s, font, dim);
        }
        p.fill(Rect::new(all.search.x, all.rows.y - 1.0, all.search.w, 1.0), line);

        let rows = self.rows();
        let chosen = place(&rows, self.at);
        for (n, row) in rows.iter().enumerate().skip(self.top).take(self.lines(&all)) {
            let r = Self::row(&all, n - self.top);
            let name = Rect::new(r.x + pad + 3.0, r.y, Self::value(&all, r).x - r.x - 2.0 * pad - 3.0, r.h);
            match row {
                Row::Head(h) => p.text(h, Rect { w: r.w - 2.0 * pad, ..name }, font, dim),
                Row::Item(i) => {
                    let i = &self.items[*i];
                    if n == chosen {
                        p.fill(r, line);
                    }
                    if i.changed() {
                        p.fill(Rect { w: 3.0, ..r }, accent);
                    }
                    let inside = Rect { x: name.x + pad, w: name.w - pad, ..name };
                    p.text(words::known(&i.name), inside, font, text);
                    self.draw_value(p, &all, i, r, n == chosen);
                }
            }
        }
        if rows.is_empty() {
            let r = Self::row(&all, 0);
            p.text(t!("nothing found"), Rect::new(r.x + pad + 3.0, r.y, r.w - 2.0 * pad, r.h), font, dim);
        }
        // More than shows: where in all of it this is.
        let shown = self.lines(&all);
        if shown < rows.len() {
            let (h, n) = (all.rows.h, rows.len() as f32);
            let bar = Rect::new(size.0 - 2.0, all.rows.y + h * self.top as f32 / n, 2.0, h * shown as f32 / n);
            p.fill(bar, dim);
        }
        self.draw_choices(p, &all);
        self.draw_help(p, &all);
    }

    fn typing(&self, p: &mut Paper, f: &super::Field, r: Rect, cursor: bool) {
        let color = |c| self.config.colors.get(c, self.accent);
        let font = self.config.font_size;
        // (What is before the cursor shows, when all of it does not fit.)
        let mut from = 0;
        while p.width(&f.text[from..f.at], font) > r.w - 2.0 {
            from += f.text[from..].chars().next().map_or(1, char::len_utf8);
        }
        p.text(&f.text[from..], r, font, color(Color::Text));
        if cursor {
            let x = r.x + p.width(&f.text[from..f.at], font);
            p.fill(Rect::new(x, r.y + (r.h - font * 1.3) / 2.0, 1.5, font * 1.3), color(Color::Accent));
        }
    }

    fn draw_value(&self, p: &mut Paper, all: &Parts, i: &Item, r: Rect, chosen: bool) {
        let color = |c| self.config.colors.get(c, self.accent);
        let (font, high, pad) = (self.config.font_size, all.high, all.pad);
        let mut v = Self::value(all, r);
        if let Some(f) = self.field.as_ref().filter(|_| chosen) {
            let field = Rect::new(v.x - pad, v.y + 2.0, v.w + pad, v.h - 4.0);
            p.fill(field, color(Color::Background));
            p.outline(field, 1.0, color(Color::Accent));
            return self.typing(p, f, Rect { x: field.x + pad / 2.0, w: field.w - pad, ..field }, true);
        }
        if chosen && self.steps() {
            for (b, sign) in Self::buttons(all, r).into_iter().zip(["-", "+"]) {
                let b = b.inside((high * 0.15).round());
                p.outline(b, 1.0, color(Color::Dim));
                let w = p.width(sign, font);
                p.text(sign, Rect { x: b.x + (b.w - w) / 2.0, ..b }, font, color(Color::Text));
            }
            v.w -= 2.0 * high + pad / 2.0;
        }
        if i.kind == Kind::Flag {
            let side = (font * 0.6).round();
            p.mark(Rect { x: v.x + v.w - side, w: side, ..v }, font, i.value == "true", &self.config, self.accent);
            return;
        }
        let shown = i.shown();
        let waits = chosen && self.wants_all_keys();
        let nothing = match i.kind {
            Kind::Key(_) => t!("no key"),
            Kind::Command => "",
            _ => t!("not set"),
        };
        let (shown, look) = if waits {
            (t!("press a key").into(), Color::Accent)
        } else if shown.is_empty() {
            (nothing.into(), Color::Dim)
        } else {
            (shown, Color::Text)
        };
        let square = if let Some(c) = self.swatch(i) {
            let s = (font * 1.1).round();
            let at = Rect::new(v.x + v.w - s, v.y + ((v.h - s) / 2.0).round(), s, s);
            p.fill(at, c);
            p.outline(at, 1.0, color(Color::Dim));
            s + pad
        } else {
            0.0
        };
        let w = (p.width(&shown, font) + 1.0).min(v.w - square);
        p.text(&shown, Rect { x: v.x + v.w - square - w, w, ..v }, font, color(look));
    }

    fn draw_choices(&self, p: &mut Paper, all: &Parts) {
        let Some(((r, first), (words, at))) = self.open_choices(all).zip(self.choices()) else { return };
        let Some(i) = self.chosen() else { return };
        let color = |c| self.config.colors.get(c, self.accent);
        p.fill(r, color(Color::Background));
        let lines = ((r.h - 2.0) / all.high).round() as usize;
        for (n, word) in words.iter().enumerate().skip(first).take(lines) {
            let one = Rect::new(r.x + 1.0, r.y + 1.0 + (n - first) as f32 * all.high, r.w - 2.0, all.high);
            if n == at {
                p.fill(one, color(Color::Line));
            }
            let inside = Rect { x: one.x + all.pad, w: one.w - 2.0 * all.pad, ..one };
            p.text(&i.show(word), inside, self.config.font_size, color(Color::Text));
        }
        p.outline(r, 1.0, color(Color::Dim));
    }

    fn draw_help(&self, p: &mut Paper, all: &Parts) {
        let color = |c| self.config.colors.get(c, self.accent);
        let (font, pad, h) = (self.config.font_size, all.pad, all.help);
        p.fill(Rect::new(h.x, h.y, h.w, 1.0), color(Color::Line));
        let step = (font * 1.5).round();
        let mut r = Rect::new(h.x + pad + 3.0, h.y + pad, h.w - 2.0 * pad - 3.0, step);
        let hint = Rect { y: h.y + h.h - pad - step, ..r };
        let mut say = |p: &mut Paper, text: &str, most: usize, c: Rgba| {
            for l in p.fonts.wrap(text, font, p.scale(), r.w, most) {
                p.text(&l, r, font, c);
                r.y += step;
            }
        };
        if let Some((note, bad)) = &self.note {
            say(p, note, TEXT + 1, color(if *bad { Color::Urgent } else { Color::Text }));
        } else if let Some(i) = self.chosen() {
            let app = if i.app == App::Uwc { "uwc" } else { "oblong" };
            say(p, &format!("{app}: {}", way_text(i)), 1, color(Color::Dim));
            say(p, &about(i), TEXT, color(Color::Text));
        }
        p.text(&self.hint(), hint, font, color(Color::Dim));
    }
}

/// The row of an item among all of them.
fn place(rows: &[Row], item: usize) -> usize {
    let items = rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Item(_)));
    items.map(|(n, _)| n).nth(item).unwrap_or(0)
}

/// What it is called in the file.
fn way_text(i: &Item) -> String {
    let step = |s: &crate::edit::Step| s.of.as_ref().map_or(s.name.clone(), |of| format!("{} \"{of}\"", s.name));
    i.way.iter().map(step).collect::<Vec<_>>().join(" / ")
}

fn about(i: &Item) -> String {
    let mut c = i.about.chars();
    let first = c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect::<String>());
    let end = if first.is_empty() || first.ends_with(['.', ':']) { " " } else { ". " };
    format!("{first}{end}{}", i.more).trim().to_string()
}

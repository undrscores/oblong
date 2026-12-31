//! The panel with sliders and switches, and the one slider that shows for a moment after a key. What is in it is made in
//! shell/levels.rs; here is where it lies and how it looks.

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Volume,
    Microphone,
    Brightness,
}

/// What a row changes.
#[derive(Clone, PartialEq, Debug)]
pub enum What {
    Level(Level),
    /// Use these speakers, or this microphone: the name the sound server has for it.
    Output(String),
    Input(String),
    /// How loud this program is.
    Program(String),
    /// What plays: Enter goes on or pauses, the arrows go to the one before and after.
    Media,
    Hdr,
    Night,
    Awake,
    Quiet,
    Game,
    /// The power profile.
    Profile,
    Network,
    Bluetooth,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    /// From 0 to 1, and in words. `quiet`: it does nothing now (no sound).
    Slider {
        at: f32,
        text: String,
        quiet: bool,
    },
    Switch(bool),
    /// One of several.
    Choice(bool),
    /// It opens a list of its own; what is so now.
    More(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub what: What,
    pub label: String,
    pub value: Value,
}

fn high(c: &Config) -> f32 {
    (c.font_size * 2.2).round()
}

/// Of the panel with this many rows.
pub fn size(rows: usize, c: &Config) -> (u32, u32) {
    let h = rows as f32 * high(c) + 2.0 * (c.border.ceil() + (c.padding / 2.0).round());
    (c.controls.width as u32, h as u32)
}

pub fn level_size(c: &Config) -> (u32, u32) {
    (c.level.width as u32, (high(c) + 2.0 * c.border.ceil()) as u32)
}

fn place(i: usize, c: &Config, width: f32) -> Rect {
    let b = c.border.ceil();
    Rect::new(b, b + (c.padding / 2.0).round() + i as f32 * high(c), width - 2.0 * b, high(c))
}

/// Where the slider itself is, in its row: right of the longest name, which is another one in another language.
fn track(r: Rect, c: &Config) -> Rect {
    let names = [t!("Microphone"), t!("Brightness"), t!("Night light"), t!("Do not disturb"), t!("Power profile")];
    let longest = names.iter().map(|n| n.chars().count()).max().unwrap_or(0) as f32;
    let (left, right) = (c.font_size * (longest * 0.53).max(7.5) + c.padding, c.font_size * 4.5 + c.padding);
    let h = (c.font_size * 0.6).round();
    Rect::new(r.x + left, r.y + ((r.h - h) / 2.0).round(), (r.w - left - right).max(1.0), h)
}

pub fn row_at(y: f32, rows: usize, c: &Config) -> Option<usize> {
    (0..rows).find(|i| place(*i, c, c.controls.width).has((c.border.ceil() + 1.0, y)))
}

/// What a slider is at when the pointer is there.
pub fn value_at(x: f32, c: &Config) -> f32 {
    let t = track(place(0, c, c.controls.width), c);
    ((x - t.x) / t.w).clamp(0.0, 1.0)
}

pub fn draw(p: &mut Paper, rows: &[Row], at: usize, c: &Config, uwc: Rgba, size: Rect) {
    p.fill(size, c.colors.get(Color::Background, uwc));
    p.outline(size, c.border, c.colors.get(Color::Line, uwc));
    for (i, r) in rows.iter().enumerate() {
        let place = place(i, c, size.w);
        if i == at {
            p.fill(place, c.colors.get(Color::Line, uwc));
        }
        draw_row(p, r, place, c, uwc);
    }
}

pub fn draw_level(p: &mut Paper, row: &Row, c: &Config, uwc: Rgba, size: Rect) {
    p.fill(size, c.colors.get(Color::Background, uwc));
    p.outline(size, c.border, c.colors.get(Color::Line, uwc));
    draw_row(p, row, size, c, uwc);
}

fn draw_row(p: &mut Paper, row: &Row, r: Rect, c: &Config, uwc: Rgba) {
    let color = |n| c.colors.get(n, uwc);
    let (font, pad) = (c.font_size, c.padding);
    let mark = |p: &mut Paper, x: f32, on: bool| p.mark(Rect { x, ..r }, font, on, c, uwc);
    match &row.value {
        Value::Slider { at, text, quiet } => {
            let t = track(r, c);
            p.text(&row.label, Rect::new(r.x + pad, r.y, t.x - r.x - 1.5 * pad, r.h), font, color(Color::Text));
            let full = Rect::new(t.x, t.y, (t.w * at.clamp(0.0, 1.0)).round(), t.h);
            p.fill(full, color(if *quiet { Color::Dim } else { Color::Accent }));
            p.outline(t, 1.0, color(Color::Dim));
            let w = p.width(text, font);
            let right = Rect::new(r.x + r.w - pad - w, r.y, w, r.h);
            p.text(text, right, font, color(if *quiet { Color::Dim } else { Color::Text }));
        }
        Value::Switch(on) => {
            p.text(
                &row.label,
                Rect::new(r.x + pad, r.y, track(r, c).x - r.x - 1.5 * pad, r.h),
                font,
                color(Color::Text),
            );
            let s = mark(p, track(r, c).x, *on);
            let word = Rect::new(track(r, c).x + s + pad, r.y, r.w / 2.0, r.h);
            p.text(
                if *on { t!("on") } else { t!("off") },
                word,
                font,
                color(if *on { Color::Text } else { Color::Dim }),
            );
        }
        Value::More(text) => {
            p.text(
                &row.label,
                Rect::new(r.x + pad, r.y, track(r, c).x - r.x - 1.5 * pad, r.h),
                font,
                color(Color::Text),
            );
            let x = track(r, c).x;
            p.text(text, Rect::new(x, r.y, r.x + r.w - pad - x, r.h), font, color(Color::Dim));
        }
        Value::Choice(on) => {
            // Below the slider that it belongs to.
            let x = track(r, c).x;
            let s = mark(p, x, *on);
            let label = Rect::new(x + s + pad, r.y, r.x + r.w - pad - (x + s + pad), r.h);
            p.text(&row.label, label, font, color(if *on { Color::Text } else { Color::Dim }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_sliders() {
        let c = Config::default();
        let h = size(3, &c).1 as f32;
        assert_eq!((row_at(0.0, 3, &c), row_at(h - 1.0, 3, &c)), (None, None), "the edges are no row");
        assert_eq!((row_at(10.0, 3, &c), row_at(h / 2.0, 3, &c), row_at(h - 10.0, 3, &c)), (Some(0), Some(1), Some(2)));
        assert_eq!((value_at(0.0, &c), value_at(c.controls.width, &c)), (0.0, 1.0));
        let t = track(place(0, &c, c.controls.width), &c);
        assert!((value_at(t.x + t.w / 2.0, &c) - 0.5).abs() < 0.01);
    }
}

//! Drawing on a screenshot before it is saved: what was done to it, what it looks like, and the tools. The same code draws
//! it on the screen and into the picture, so that they are the same.

use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

use crate::config::{Color, Config, Rgba};
use crate::draw::{Fonts, Paper, Rect};
use crate::shot::{between, Picture};

type Point = (f32, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Crop,
    Box,
    Arrow,
    Text,
    /// It is gone, not blurred: what is blurred can often be read again.
    Redact,
}

const TOOLS: [(Tool, char); 5] =
    [(Tool::Crop, 'c'), (Tool::Box, 'b'), (Tool::Arrow, 'a'), (Tool::Text, 't'), (Tool::Redact, 'r')];

/// What a key or a click means.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Do {
    Take(Tool),
    Undo,
    Save,
    Close,
}

#[derive(Clone, PartialEq, Debug)]
enum Step {
    /// Only this is left.
    Crop(Rect),
    Box(Rect),
    Arrow(Point, Point),
    Text(Point, String),
    Redact(Rect),
}

/// Less than this is a hand that shook.
const LEAST: f32 = 3.0;

/// A picture of a monitor that is being drawn on. All is in px of the monitor.
#[derive(Debug)]
pub struct Marks {
    /// The part that was chosen.
    start: Rect,
    steps: Vec<Step>,
    pub tool: Tool,
    drag: Option<(Point, Point)>,
    typing: Option<(Point, String)>,
    /// Where the tools are.
    buttons: Vec<(Rect, Do)>,
}

impl Marks {
    pub fn new(part: Rect) -> Self {
        Self { start: part, steps: Vec::new(), tool: Tool::Box, drag: None, typing: None, buttons: Vec::new() }
    }

    /// What there will be of it.
    pub fn part(&self) -> Rect {
        let crop = self.steps.iter().rev().find_map(|s| if let Step::Crop(r) = s { Some(*r) } else { None });
        crop.unwrap_or(self.start)
    }

    pub fn is_drawing(&self) -> bool {
        self.drag.is_some()
    }

    fn inside(&self, (x, y): Point) -> Point {
        let p = self.part();
        (x.clamp(p.x, p.x + p.w), y.clamp(p.y, p.y + p.h))
    }

    /// What is being drawn, as far as it is.
    fn drawn(&self) -> Option<Step> {
        let (a, b) = self.drag?;
        let r = between(a, b);
        if r.w.max(r.h) <= LEAST {
            return None;
        }
        Some(match self.tool {
            Tool::Crop if r.w.min(r.h) > LEAST => Step::Crop(r),
            Tool::Box => Step::Box(r),
            Tool::Arrow => Step::Arrow(a, b),
            Tool::Redact => Step::Redact(r),
            Tool::Crop | Tool::Text => return None,
        })
    }

    fn typed(&mut self) {
        let text = self.typing.take().filter(|t| !t.1.trim().is_empty());
        self.steps.extend(text.map(|(at, t)| Step::Text(at, t)));
    }

    /// The button goes down. Returns what the shell is to do.
    pub fn press(&mut self, at: Point) -> Option<Do> {
        if let Some(d) = self.buttons.iter().find(|b| b.0.has(at)).map(|b| b.1) {
            return self.act(d);
        }
        self.typed();
        if self.part().has(at) {
            if self.tool == Tool::Text {
                self.typing = Some((at, String::new()));
            } else {
                self.drag = Some((at, at));
            }
        }
        None
    }

    pub fn moved(&mut self, to: Point) {
        let to = self.inside(to);
        if let Some(d) = &mut self.drag {
            d.1 = to;
        }
    }

    pub fn release(&mut self, at: Point) {
        self.moved(at);
        let step = self.drawn();
        self.steps.extend(step);
        self.drag = None;
    }

    fn act(&mut self, what: Do) -> Option<Do> {
        self.drag = None;
        match what {
            Do::Undo if self.typing.take().is_none() => drop(self.steps.pop()),
            Do::Undo => (),
            Do::Take(t) => {
                self.typed();
                self.tool = t;
            }
            Do::Save => {
                self.typed();
                return Some(Do::Save);
            }
            Do::Close => return Some(Do::Close),
        }
        None
    }

    pub fn key(&mut self, e: &KeyEvent, held: Modifiers) -> Option<Do> {
        let letter = e.keysym.key_char().map(|c| c.to_ascii_lowercase());
        if held.ctrl && letter == Some('z') {
            return self.act(Do::Undo);
        }
        if let Some((_, text)) = &mut self.typing {
            match e.keysym {
                Keysym::Return | Keysym::KP_Enter => self.typed(),
                Keysym::Escape => self.typing = None,
                Keysym::BackSpace => drop(text.pop()),
                _ if held.ctrl || held.logo => (),
                _ => text.extend(e.utf8.iter().flat_map(|t| t.chars()).filter(|c| !c.is_control())),
            }
            return None;
        }
        let what = match e.keysym {
            Keysym::Return | Keysym::KP_Enter => Do::Save,
            Keysym::Escape => Do::Close,
            Keysym::BackSpace => Do::Undo,
            _ if held.ctrl || held.alt || held.logo => return None,
            _ if letter == Some('z') => Do::Undo,
            _ => Do::Take(TOOLS.iter().find(|t| Some(t.1) == letter)?.0),
        };
        self.act(what)
    }

    fn marks(&self, p: &mut Paper, c: &Config, uwc: Rgba) {
        // (Never see-through, whatever the colors are: what is under it has to be gone.)
        let solid = |n| {
            let [r, g, b, _] = c.colors.get(n, uwc);
            [r, g, b, 255]
        };
        let (ink, width, size) = (solid(c.screenshot.mark_color), c.screenshot.mark_width, c.screenshot.mark_font_size);
        let typing = self.typing.as_ref().map(|(at, t)| Step::Text(*at, t.clone()));
        for s in self.steps.iter().cloned().chain(self.drawn()).chain(typing) {
            match s {
                Step::Crop(_) => (),
                Step::Box(r) => p.outline(r, width, ink),
                Step::Arrow(from, to) => p.arrow(from, to, width, ink),
                Step::Redact(r) => p.fill(r, solid(Color::Background)),
                Step::Text((x, y), t) => {
                    let w = p.width(&t, size) + 1.0;
                    p.text(&t, Rect::new(x, y - size * 0.7, w, size * 1.4), size, ink);
                }
            }
        }
    }

    /// The picture as it is saved.
    pub fn done(&self, screen: &Picture, all: (f32, f32), fonts: &mut Fonts, c: &Config, uwc: Rgba) -> Picture {
        let mut px = vec![0; screen.px.len()];
        let scale = screen.w as f32 / all.0.max(1.0);
        let mut p = Paper::new(&mut px, (screen.w as i32, screen.h as i32), scale, fonts);
        p.cover(screen, Rect::new(0.0, 0.0, all.0, all.1));
        self.marks(&mut p, c, uwc);
        Picture { w: screen.w, h: screen.h, px }.cut(self.part(), all)
    }

    pub fn draw(&mut self, p: &mut Paper, (bright, dark): (&Picture, &Picture), c: &Config, uwc: Rgba, all: Rect) {
        let color = |n| c.colors.get(n, uwc);
        let part = if let Some(Step::Crop(r)) = self.drawn() { r } else { self.part() };
        p.cover(bright, part);
        self.marks(p, c, uwc);
        if let Some(((x, y), t)) = &self.typing {
            let size = c.screenshot.mark_font_size;
            let end = x + p.width(t, size) + 1.0;
            p.fill(Rect::new(end, y - size * 0.7, 2.0, size * 1.4), color(Color::Accent));
        }
        // What is around it, over what was drawn too far.
        let (right, below) = (part.x + part.w, part.y + part.h);
        for r in [
            Rect::new(0.0, 0.0, all.w, part.y),
            Rect::new(0.0, below, all.w, all.h - below),
            Rect::new(0.0, part.y, part.x, part.h),
            Rect::new(right, part.y, all.w - right, part.h),
        ] {
            p.cover(dark, r);
        }
        let b = c.border.max(1.0);
        let around = Rect::new(part.x - b, part.y - b, part.w + 2.0 * b, part.h + 2.0 * b);
        p.outline(around, b, color(Color::Accent));
        self.buttons.clear();
        if self.drag.is_none() {
            self.tools(p, part, c, uwc, all);
        }
    }

    /// Below the part, above it, or over it where there is no room.
    fn tools(&mut self, p: &mut Paper, part: Rect, c: &Config, uwc: Rgba, all: Rect) {
        let color = |n| c.colors.get(n, uwc);
        let (font, pad) = (c.font_size, c.padding);
        let high = (font * 1.4 + pad).round();
        let name = |t| match t {
            Tool::Crop => t!("crop"),
            Tool::Box => t!("box"),
            Tool::Arrow => t!("arrow"),
            Tool::Text => t!("text"),
            Tool::Redact => t!("redact"),
        };
        let mut cells: Vec<(String, Do)> =
            TOOLS.iter().map(|(t, k)| (format!("{}: {}", k.to_ascii_uppercase(), name(*t)), Do::Take(*t))).collect();
        cells.push((format!("Z: {}", t!("undo")), Do::Undo));
        cells.push((format!("Enter: {}", t!("save")), Do::Save));
        cells.push((format!("Escape: {}", t!("nothing")), Do::Close));
        let widths: Vec<f32> = cells.iter().map(|c| p.width(&c.0, font).ceil() + 2.0 * pad).collect();
        let w: f32 = widths.iter().sum();
        let gap = pad / 2.0 + c.border.max(1.0);
        let y = if part.y + part.h + gap + high <= all.h {
            part.y + part.h + gap
        } else if part.y >= high + gap {
            part.y - high - gap
        } else {
            all.h - 2.0 * high
        };
        let mut x = (part.x + (part.w - w) / 2.0).min(all.w - w).max(0.0).round();
        let whole = Rect::new(x, y.round(), w, high);
        p.fill(whole, color(Color::Background));
        for ((text, what), w) in cells.into_iter().zip(widths) {
            let r = Rect { x, w, ..whole };
            let is = what == Do::Take(self.tool);
            if is {
                p.fill(r, color(Color::Accent));
            }
            let off = what == Do::Undo && self.steps.is_empty() && self.typing.is_none();
            let ink =
                if is { c.colors.on(Color::Accent, uwc) } else { color(if off { Color::Dim } else { Color::Text }) };
            p.text(&text, Rect { x: x + pad, w: w - pad, ..r }, font, ink);
            self.buttons.push((r, what));
            x += w;
        }
        p.outline(whole, c.border, color(Color::Line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(m: &mut Marks, a: Point, b: Point) {
        assert_eq!(m.press(a), None);
        m.moved(b);
        m.release(b);
    }

    fn press(m: &mut Marks, k: Keysym, text: &str) -> Option<Do> {
        let e = KeyEvent { time: 0, raw_code: 0, keysym: k, utf8: Some(text.into()) };
        m.key(&e, Modifiers::default())
    }

    fn screen() -> Picture {
        Picture { w: 200, h: 100, px: [10, 20, 30, 255].repeat(200 * 100) }
    }

    fn at(p: &Picture, x: usize, y: usize) -> [u8; 3] {
        p.px[(y * p.w + x) * 4..][..3].try_into().unwrap()
    }

    #[test]
    fn what_is_hidden_is_gone() {
        let (mut c, mut fonts) = (Config::default(), Fonts::new());
        c.colors.background = [0, 0x11, 0x22, 0];
        // (The screen has twice as many px as the monitor says.)
        let mut m = Marks::new(Rect::new(10.0, 10.0, 50.0, 30.0));
        press(&mut m, Keysym::r, "r");
        drag(&mut m, (20.0, 20.0), (30.0, 30.0));
        let p = m.done(&screen(), (100.0, 50.0), &mut fonts, &c, [1, 2, 3, 255]);
        assert_eq!((p.w, p.h), (100, 60));
        for y in 0..60 {
            for x in 0..100 {
                let hidden = (20..40).contains(&x) && (20..40).contains(&y);
                assert_eq!(at(&p, x, y), if hidden { [0x22, 0x11, 0] } else { [10, 20, 30] }, "{x} {y}");
            }
        }
    }

    #[test]
    fn crops_and_undoes() {
        let mut m = Marks::new(Rect::new(0.0, 0.0, 100.0, 50.0));
        press(&mut m, Keysym::c, "c");
        drag(&mut m, (10.0, 10.0), (50.0, 40.0));
        // (It starts in what is left, and ends there.)
        drag(&mut m, (20.0, 20.0), (90.0, 90.0));
        assert_eq!(m.part(), Rect::new(20.0, 20.0, 30.0, 20.0));
        drag(&mut m, (5.0, 5.0), (30.0, 30.0));
        drag(&mut m, (25.0, 25.0), (26.0, 26.0));
        assert_eq!(m.steps.len(), 2);
        press(&mut m, Keysym::z, "z");
        assert_eq!(m.part(), Rect::new(10.0, 10.0, 40.0, 30.0));
        press(&mut m, Keysym::BackSpace, "");
        press(&mut m, Keysym::BackSpace, "");
        assert_eq!(m.part(), m.start);
    }

    #[test]
    fn letters_are_text_while_typing() {
        let mut m = Marks::new(Rect::new(0.0, 0.0, 100.0, 50.0));
        press(&mut m, Keysym::t, "t");
        m.press((10.0, 10.0));
        for (k, t) in [(Keysym::b, "b"), (Keysym::x, "x"), (Keysym::BackSpace, "\u{8}"), (Keysym::z, "z")] {
            assert_eq!(press(&mut m, k, t), None);
        }
        assert_eq!(press(&mut m, Keysym::Return, "\r"), None);
        assert_eq!(m.steps, [Step::Text((10.0, 10.0), "bz".into())]);
        // Nothing typed is nothing, and Escape is out of the text first.
        m.press((20.0, 20.0));
        assert_eq!(press(&mut m, Keysym::Escape, "\u{1b}"), None);
        assert_eq!(press(&mut m, Keysym::Escape, "\u{1b}"), Some(Do::Close));
        m.press((20.0, 20.0));
        press(&mut m, Keysym::c, "c");
        m.press((30.0, 30.0));
        assert_eq!((m.steps.len(), m.tool), (2, Tool::Text));
        assert_eq!(m.act(Do::Save), Some(Do::Save));
        assert_eq!(m.steps.len(), 2);
    }
}

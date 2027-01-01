//! Drawing with the CPU, straight into the memory that uwc shows: rectangles and text, and nothing else.

use std::collections::HashMap;
use std::process::Command;

use cosmic_text::{
    Attrs, Buffer, Ellipsize, Family, FeatureTag, FontFeatures, FontSystem, Metrics, Shaping, SwashCache,
};

use crate::config::{Color, Config, Rgba};
use crate::shot::Picture;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn has(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn inside(&self, by: f32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2.0 * by, self.h - 2.0 * by)
    }

    /// What is in both.
    pub fn cut(&self, to: &Self) -> Self {
        let (x, y) = (self.x.max(to.x), self.y.max(to.y));
        let (r, b) = ((self.x + self.w).min(to.x + to.w), (self.y + self.h).min(to.y + to.h));
        Self::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
}

/// In letters.
const LONGEST: usize = 4000;

#[derive(Hash, PartialEq, Eq, Clone)]
struct Line {
    text: String,
    size: u32,
    /// Where it ends with an ellipsis, or goes on in the next line, in px of the screen.
    room: Option<u32>,
    wrap: bool,
}

pub struct Fonts {
    system: FontSystem,
    glyphs: SwashCache,
    /// Text that was laid out before, with its width: most of it stays the same from one frame to the next.
    /// None: there is no font at all, where the library gives up, and with it oblong would.
    lines: HashMap<Line, (Option<Buffer>, f32)>,
    asked: String,
    family: Option<String>,
}

/// The font that the system uses for this name, as fontconfig says ("sans-serif" is a setting too).
fn family(name: &str) -> Option<String> {
    let name = if name == "system" { "sans-serif" } else { name };
    let out = Command::new("fc-match").args(["-f", "%{family[0]}", name]).output().ok()?;
    let found = String::from_utf8(out.stdout).ok()?;
    (!found.is_empty()).then_some(found)
}

impl Fonts {
    pub fn new() -> Self {
        let (glyphs, lines) = (SwashCache::new(), HashMap::new());
        Self { system: FontSystem::new(), glyphs, lines, asked: String::new(), family: None }
    }

    /// The family that is drawn with, if the system could say.
    pub fn family(&self) -> Option<&str> {
        self.family.as_deref()
    }

    pub fn set(&mut self, name: &str) {
        if self.asked != name {
            self.asked = name.into();
            self.family = family(name);
            self.lines.clear();
        }
    }

    fn line(&mut self, text: &str, px: f32, room: Option<f32>, wrap: bool) -> (Line, f32) {
        if self.lines.len() > 500 {
            self.lines.clear();
        }
        // (No line shows as many letters, and to look at all that a program can send takes long.)
        let end = text.char_indices().nth(LONGEST).filter(|_| !wrap);
        let text = end.map_or(text, |(i, _)| &text[..i]);
        let key = Line { text: text.into(), size: (px * 8.0) as u32, room: room.map(|r| r.max(0.0) as u32), wrap };
        let (_, w) = self.lines.entry(key.clone()).or_insert_with(|| {
            if self.system.db().is_empty() {
                return (None, text.chars().count() as f32 * px * 0.6);
            }
            let mut b = Buffer::new(&mut self.system, Metrics::new(px, px * 1.25));
            if let Some(r) = key.room {
                if !wrap {
                    b.set_wrap(cosmic_text::Wrap::None);
                    b.set_ellipsize(Ellipsize::End(cosmic_text::EllipsizeHeightLimit::Lines(1)));
                }
                b.set_size(Some(r as f32), None);
            }
            // Digits of one width: a clock does not move about.
            let mut features = FontFeatures::new();
            features.enable(FeatureTag::new(b"tnum"));
            let name = match (&self.family, self.asked.as_str()) {
                (Some(f), _) => Family::Name(f),
                (None, "system" | "sans-serif") => Family::SansSerif,
                (None, "monospace") => Family::Monospace,
                (None, name) => Family::Name(name),
            };
            b.set_text(text, &Attrs::new().family(name).font_features(features), Shaping::Advanced, None);
            b.shape_until_scroll(&mut self.system, false);
            let w = b.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
            (Some(b), w)
        });
        let w = *w;
        (key, w)
    }

    /// How wide a text is that is drawn at this scale.
    pub fn width(&mut self, text: &str, size: f32, scale: f32) -> f32 {
        self.line(text, size * scale, None, false).1 / scale
    }

    /// The lines of a text that is as wide as this, at most so many: what is left is in the last one.
    pub fn wrap(&mut self, text: &str, size: f32, scale: f32, width: f32, most: usize) -> Vec<String> {
        let (key, _) = self.line(text, size * scale, Some(width * scale), true);
        let Some(buffer) = &self.lines[&key].0 else { return vec![text.replace('\n', " ")] };
        // (Where each begins and ends, in letters of its own part of the text.)
        let ends = |r: &cosmic_text::LayoutRun| {
            let start = r.glyphs.iter().map(|g| g.start).min().unwrap_or(0);
            r.text[start..r.glyphs.iter().map(|g| g.end).max().unwrap_or(start)].trim().to_string()
        };
        let mut lines: Vec<_> = buffer.layout_runs().map(|r| ends(&r)).collect();
        if lines.len() > most {
            let rest = lines.split_off(most.max(1) - 1);
            lines.push(rest.join(" "));
        }
        lines
    }
}

/// `c` over what is in `d`: blue, green, red, alpha, premultiplied, as wl_shm wants it.
fn over(d: &mut [u8], c: Rgba, cover: u32) {
    let a = c[3] as u32 * cover / 255;
    for (d, s) in d.iter_mut().zip([c[2], c[1], c[0], 255]) {
        *d = ((s as u32 * a + *d as u32 * (255 - a) + 127) / 255) as u8;
    }
}

pub struct Paper<'a> {
    px: &'a mut [u8],
    size: (i32, i32),
    scale: f32,
    pub fonts: &'a mut Fonts,
}

impl<'a> Paper<'a> {
    pub fn new(px: &'a mut [u8], size: (i32, i32), scale: f32, fonts: &'a mut Fonts) -> Self {
        px.fill(0);
        Self { px, size, scale, fonts }
    }

    /// The edges are on whole px of the screen, so they are sharp at any scale.
    pub fn fill(&mut self, r: Rect, c: Rgba) {
        let at = |v: f32, max: i32| ((v * self.scale).round() as i32).clamp(0, max);
        let (x0, x1) = (at(r.x, self.size.0), at(r.x + r.w, self.size.0));
        for y in at(r.y, self.size.1)..at(r.y + r.h, self.size.1) {
            let row = (y * self.size.0) as usize * 4;
            for d in self.px[row + x0 as usize * 4..row + (x1.max(x0)) as usize * 4].as_chunks_mut::<4>().0 {
                over(d, c, 255);
            }
        }
    }

    /// A line of this width inside the edge of the rectangle.
    pub fn outline(&mut self, r: Rect, width: f32, c: Rgba) {
        if width <= 0.0 {
            return;
        }
        // (At least 1 px of the screen, and the same on all sides.)
        let w = ((width * self.scale).round().max(1.0) / self.scale).min(r.w / 2.0).min(r.h / 2.0);
        self.fill(Rect::new(r.x, r.y, r.w, w), c);
        self.fill(Rect::new(r.x, r.y + r.h - w, r.w, w), c);
        self.fill(Rect::new(r.x, r.y + w, w, r.h - 2.0 * w), c);
        self.fill(Rect::new(r.x + r.w - w, r.y + w, w, r.h - 2.0 * w), c);
    }

    /// For what is drawn on a screenshot; the shell itself has only rectangles.
    pub fn arrow(&mut self, from: (f32, f32), to: (f32, f32), width: f32, c: Rgba) {
        let s = self.scale;
        let (x, y, long) = (to.0 - from.0, to.1 - from.1, (to.0 - from.0).hypot(to.1 - from.1));
        if long <= 0.0 {
            return;
        }
        let (ux, uy, half) = (x / long, y / long, width.max(1.0) * s / 2.0);
        // (A short one is no more than its point.)
        let head = (half * 7.0).min(long * s);
        let (wide, long) = (head * 0.55, long * s);
        let edge = head.hypot(wide);
        let range = |a: f32, b: f32, max: i32| {
            let at = |v: f32| (v as i32).clamp(0, max);
            at((a.min(b) * s - wide - half - 1.0).floor())..at((a.max(b) * s + wide + half + 2.0).ceil())
        };
        for py in range(from.1, to.1, self.size.1) {
            for px in range(from.0, to.0, self.size.0) {
                let (dx, dy) = (px as f32 + 0.5 - from.0 * s, py as f32 + 0.5 - from.1 * s);
                // Along it, and beside it.
                let (along, beside) = (dx * ux + dy * uy, (dy * ux - dx * uy).abs());
                let shaft = (beside - half).max(-along).max(along - (long - head));
                let point = (((along - long) * wide + beside * head) / edge).max(long - head - along);
                let covers = (0.5 - shaft.min(point)).clamp(0.0, 1.0);
                if covers > 0.0 {
                    let i = (py * self.size.0 + px) as usize * 4;
                    over(&mut self.px[i..i + 4], c, (covers * 255.0) as u32);
                }
            }
        }
    }

    /// This part of a picture that is laid over all of the paper.
    pub fn cover(&mut self, p: &Picture, part: Rect) {
        self.image(p, Rect::new(0.0, 0.0, self.size.0 as f32 / self.scale, self.size.1 as f32 / self.scale), part);
    }

    /// A picture that is laid over `r`; only what is in `part` of the paper shows.
    pub fn image(&mut self, p: &Picture, r: Rect, part: Rect) {
        let at = |v: f32| (v * self.scale).round() as i32;
        let (left, top) = (at(r.x), at(r.y));
        let (w, h) = (at(r.x + r.w) - left, at(r.y + r.h) - top);
        if p.px.is_empty() || w <= 0 || h <= 0 {
            return;
        }
        let end = |v: f32, max: i32, end: i32| at(v).clamp(0, max.min(end));
        let (x0, x1) = (end(part.x, self.size.0, left + w).max(left), end(part.x + part.w, self.size.0, left + w));
        let (y0, y1) = (end(part.y, self.size.1, top + h).max(top), end(part.y + part.h, self.size.1, top + h));
        for y in y0..y1 {
            let from = (y - top) as usize * p.h / h as usize * p.w * 4;
            let to = (y * self.size.0) as usize * 4;
            if w as usize == p.w && x1 > x0 {
                let (a, b) = ((x0 - left) as usize * 4, (x1 - left) as usize * 4);
                self.px[to + x0 as usize * 4..to + x1 as usize * 4].copy_from_slice(&p.px[from + a..from + b]);
                continue;
            }
            for x in x0..x1 {
                let i = from + (x - left) as usize * p.w / w as usize * 4;
                self.px[to + x as usize * 4..][..4].copy_from_slice(&p.px[i..i + 4]);
            }
        }
    }

    /// A picture that one can see through, in the middle of `r`, which has the color `behind`. In the color `ink` if
    /// nobody would see it there.
    pub fn icon(&mut self, p: &Picture, r: Rect, behind: Rgba, ink: Rgba) {
        let at = |v: f32| (v * self.scale).round() as i32;
        let (w, h) = (at(r.w).max(1) as usize, at(r.h).max(1) as usize);
        let p = p.small(w, h);
        // (Only as often as large as is sharp.)
        let by = (w / p.w).min(h / p.h).max(1);
        let hides = crate::icon::hides(&p, behind);
        let left = at(r.x) + (w - (p.w * by).min(w)) as i32 / 2;
        let top = at(r.y) + (h - (p.h * by).min(h)) as i32 / 2;
        for (i, c) in p.px.as_chunks::<4>().0.iter().enumerate().filter(|(_, c)| c[3] > 0) {
            for n in 0..by * by {
                let x = left + (i % p.w * by + n % by) as i32;
                let y = top + (i / p.w * by + n / by) as i32;
                if !(0..self.size.0).contains(&x) || !(0..self.size.1).contains(&y) {
                    continue;
                }
                let d = &mut self.px[(y * self.size.0 + x) as usize * 4..][..4];
                if hides {
                    over(d, ink, u32::from(c[3]));
                } else {
                    let left = 255 - u32::from(c[3]);
                    d.iter_mut()
                        .zip(c)
                        .for_each(|(d, c)| *d = (u32::from(*c) + u32::from(*d) * left / 255).min(255) as u8);
                }
            }
        }
    }

    pub fn width(&mut self, text: &str, size: f32) -> f32 {
        self.fonts.width(text, size, self.scale)
    }

    /// Text from the left of `r`, in the middle of its height, and no wider than it.
    pub fn text(&mut self, text: &str, r: Rect, size: f32, c: Rgba) {
        let px = size * self.scale;
        // (Half a px more: text that just fits is not cut because of how its width was rounded.)
        let fits = self.fonts.width(text, size, self.scale) <= r.w + 0.5;
        let (key, _) = self.fonts.line(text, px, (!fits).then_some(r.w * self.scale), false);
        let Some((Some(buffer), _)) = self.fonts.lines.get_mut(&key) else { return };
        let (x0, y0) =
            ((r.x * self.scale).round() as i32, ((r.y + r.h / 2.0) * self.scale - px * 0.625).round() as i32);
        let color = cosmic_text::Color::rgba(c[0], c[1], c[2], c[3]);
        let ((w, h), out) = (self.size, &mut *self.px);
        buffer.draw(&mut self.fonts.system, &mut self.fonts.glyphs, color, |x, y, _, _, c| {
            let (x, y) = (x + x0, y + y0);
            if (0..w).contains(&x) && (0..h).contains(&y) {
                let i = ((y * w + x) * 4) as usize;
                over(&mut out[i..i + 4], [c.r(), c.g(), c.b(), c.a()], 255);
            }
        });
    }

    /// A square at the left of `r` that is full or empty, for what is on or off. Returns how wide it is.
    pub fn mark(&mut self, r: Rect, font: f32, on: bool, c: &Config, uwc: Rgba) -> f32 {
        let s = (font * 0.6).round();
        let square = Rect::new(r.x, r.y + ((r.h - s) / 2.0).round(), s, s);
        if on {
            self.fill(square, c.colors.get(Color::Accent, uwc));
        }
        self.outline(square, 1.0, c.colors.get(if on { Color::Accent } else { Color::Dim }, uwc));
        s
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangles_are_sharp_and_stay_on_the_paper() {
        let (mut px, mut fonts) = (vec![9; 6 * 4 * 4], Fonts::new());
        let mut p = Paper::new(&mut px, (6, 4), 1.5, &mut fonts);
        p.fill(Rect::new(1.0, 1.0, 1.0, 1.0), [255, 0, 0, 255]);
        p.fill(Rect::new(3.0, -5.0, 90.0, 6.0), [0, 0, 255, 128]);
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&px[(y * 6 + x) * 4..][..4]).unwrap();
        assert_eq!((at(1, 1), at(2, 2), at(3, 3)), ([0; 4], [0, 0, 255, 255], [0; 4]));
        assert_eq!((at(5, 0), at(5, 1), at(5, 2)), ([128, 0, 0, 128], [128, 0, 0, 128], [0; 4]));
    }

    #[test]
    fn without_any_font_there_is_no_text() {
        let (mut px, mut fonts) = (vec![0; 40 * 20 * 4], Fonts::new());
        fonts.system = FontSystem::new_with_locale_and_db("en".into(), cosmic_text::fontdb::Database::new());
        Paper::new(&mut px, (40, 20), 1.0, &mut fonts).text("Hi", Rect::new(0.0, 0.0, 40.0, 20.0), 13.0, [255; 4]);
        assert!(px.iter().all(|p| *p == 0) && fonts.width("Hi", 10.0, 1.0) == 12.0);
    }

    #[test]
    fn text_goes_on_in_the_next_line() {
        let mut f = Fonts::new();
        if f.system.db().is_empty() {
            return; // (Nix builds without any.)
        }
        let words = "one two three four five six seven eight nine ten";
        let w = f.width("one two three four", 13.0, 1.0);
        let lines = f.wrap(words, 13.0, 1.0, w, 99);
        assert!(lines.len() > 2 && lines.iter().all(|l| f.width(l, 13.0, 1.0) <= w + 1.0), "{lines:?}");
        assert_eq!(lines.join(" "), words);
        assert_eq!(f.wrap(words, 13.0, 1.0, w, 2), [lines[0].clone(), lines[1..].join(" ")]);
        assert_eq!(f.wrap("a\n\nb", 13.0, 1.0, w, 9), ["a", "", "b"]);
        assert!(f.wrap(&"m".repeat(99), 13.0, 1.0, w, 9).len() > 1);
    }

    #[test]
    fn a_picture_that_one_can_see_through() {
        let (mut px, mut fonts) = (vec![0; 6 * 6 * 4], Fonts::new());
        let mut p = Paper::new(&mut px, (6, 6), 1.0, &mut fonts);
        let all = Rect::new(0.0, 0.0, 6.0, 6.0);
        p.fill(all, [0, 0, 0, 255]);
        let red = Picture { w: 2, h: 1, px: vec![0, 0, 128, 128, 0, 0, 0, 0] };
        p.icon(&red, Rect::new(1.0, 1.0, 5.0, 4.0), [0, 0, 0, 255], [9, 9, 9, 255]);
        let black = Picture { w: 1, h: 1, px: vec![0, 0, 0, 255] };
        p.icon(&black, Rect::new(5.0, 5.0, 4.0, 1.0), [0, 0, 0, 255], [9, 9, 9, 255]);
        p.icon(&black, Rect::new(0.0, 0.0, 1.0, 1.0), [0, 0, 0, 255], [9, 9, 9, 255]);
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&px[(y * 6 + x) * 4..][..4]).unwrap();
        // (Twice as large, and in the middle.)
        assert_eq!(
            (at(1, 2), at(2, 3), at(3, 2), at(1, 1)),
            ([0, 0, 128, 255], [0, 0, 128, 255], [0, 0, 0, 255], [0, 0, 0, 255])
        );
        assert_eq!(at(0, 0), [9, 9, 9, 255], "black on black");
    }

    #[test]
    fn cut_and_inside() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(r.cut(&Rect::new(5.0, -5.0, 10.0, 10.0)), Rect::new(5.0, 0.0, 5.0, 5.0));
        assert_eq!(r.cut(&Rect::new(20.0, 0.0, 1.0, 1.0)).w, 0.0);
        assert_eq!(r.inside(2.0), Rect::new(2.0, 2.0, 6.0, 6.0));
    }
}

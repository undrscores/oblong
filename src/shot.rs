//! Pictures of the screen: turning and cutting them, and what choosing a part of one looks like.

use smithay_client_toolkit::reexports::client::protocol::wl_output::Transform;

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};

/// Blue, green, red and 255, as it lies in the memory that uwc shows.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

impl Picture {
    /// `stride`: how many bytes a line is.
    pub fn new(w: usize, h: usize, stride: usize, from: &[u8]) -> Self {
        let mut px: Vec<u8> = from.chunks(stride).take(h).flat_map(|line| &line[..w * 4]).copied().collect();
        px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        Self { w, h, px }
    }

    /// Upright, when it is as a monitor that is turned has it.
    pub fn upright(self, turned: Transform) -> Self {
        use Transform as T;
        let (w, h) = match turned {
            T::_90 | T::_270 | T::Flipped90 | T::Flipped270 => (self.h, self.w),
            T::Normal => return self,
            _ => (self.w, self.h),
        };
        let mut px = Vec::with_capacity(self.px.len());
        for y in 0..h {
            for x in 0..w {
                let (right, below) = (w - 1 - x, h - 1 - y);
                let (fx, fy) = match turned {
                    T::_90 => (y, right),
                    T::_180 => (right, below),
                    T::_270 => (below, x),
                    T::Flipped => (right, y),
                    T::Flipped90 => (y, x),
                    T::Flipped180 => (x, below),
                    T::Flipped270 => (below, right),
                    _ => (x, y),
                };
                let i = (fy * self.w + fx) * 4;
                px.extend_from_slice(&self.px[i..i + 4]);
            }
        }
        Self { w, h, px }
    }

    /// The part of it that is this part of the monitor, which is so large.
    pub fn cut(&self, r: Rect, monitor: (f32, f32)) -> Self {
        let (sx, sy) = (self.w as f32 / monitor.0.max(1.0), self.h as f32 / monitor.1.max(1.0));
        let at = |v: f32, max: usize| (v.round().max(0.0) as usize).min(max);
        let (x0, x1) = (at(r.x * sx, self.w), at((r.x + r.w) * sx, self.w));
        let (y0, y1) = (at(r.y * sy, self.h), at((r.y + r.h) * sy, self.h));
        let (x1, y1) = (x1.max(x0), y1.max(y0));
        let line = |y: usize| &self.px[(y * self.w + x0) * 4..(y * self.w + x1) * 4];
        Self { w: x1 - x0, h: y1 - y0, px: (y0..y1).flat_map(line).copied().collect() }
    }

    /// What is at this point of the monitor, which is so large.
    pub fn color(&self, at: (f32, f32), monitor: (f32, f32)) -> Option<Rgba> {
        let i = |v: f32, all: f32, n: usize| (v / all.max(1.0) * n as f32).max(0.0) as usize;
        let (x, y) = (i(at.0, monitor.0, self.w), i(at.1, monitor.1, self.h));
        let p = self.px.get((y * self.w + x) * 4..)?.first_chunk::<4>().filter(|_| x < self.w)?;
        Some([p[2], p[1], p[0], 255])
    }

    /// Half as bright.
    pub fn dark(&self) -> Self {
        let mut p = self.clone();
        p.px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[..3].iter_mut().for_each(|c| *c /= 2));
        p
    }

    /// As small as fits in this, if it is larger.
    pub fn small(&self, w: usize, h: usize) -> Self {
        let by = (self.w as f32 / w as f32).max(self.h as f32 / h as f32);
        if by <= 1.0 {
            return self.clone();
        }
        let size = |n: usize| ((n as f32 / by) as usize).max(1);
        let (w, h) = (size(self.w), size(self.h));
        let mut px = Vec::with_capacity(w * h * 4);
        let part = |i: usize, all: usize| ((i as f32 * by) as usize, (((i + 1) as f32 * by) as usize).min(all));
        for y in 0..h {
            let (y0, y1) = part(y, self.h);
            for x in 0..w {
                let (x0, x1) = part(x, self.w);
                // (The mean of a few of them: all would take long for a large one.)
                let (dx, dy) = (((x1 - x0) / 4).max(1), ((y1 - y0) / 4).max(1));
                let (mut sum, mut n) = ([0u32; 4], 0);
                for y in (y0..y1.max(y0 + 1)).step_by(dy) {
                    for x in (x0..x1.max(x0 + 1)).step_by(dx) {
                        let i = (y.min(self.h - 1) * self.w + x.min(self.w - 1)) * 4;
                        sum.iter_mut().zip(&self.px[i..]).for_each(|(s, p)| *s += u32::from(*p));
                        n += 1;
                    }
                }
                px.extend(sum.map(|s| (s / n) as u8));
            }
        }
        Self { w, h, px }
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, self.w as u32, self.h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_compression(png::Compression::Fast);
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let rgb: Vec<u8> = self.px.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
        let mut w = e.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&rgb).and_then(|()| w.finish()).map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// On black, where it is see-through.
    pub fn from_png(data: &[u8]) -> Option<Self> {
        let mut p = Self::decode(data, usize::MAX)?;
        p.px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
        Some(p)
    }

    /// Not more than `most` px wide and high. With alpha in the place of the 255, and premultiplied.
    pub fn decode(data: &[u8], most: usize) -> Option<Self> {
        let mut d = png::Decoder::new(std::io::Cursor::new(data));
        d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
        let mut r = d.read_info().ok()?;
        if r.info().width as usize > most || r.info().height as usize > most {
            return None;
        }
        let mut from = vec![0; r.output_buffer_size()?];
        let info = r.next_frame(&mut from).ok()?;
        let each = info.color_type.samples();
        let px = from[..info.buffer_size()].chunks(each).flat_map(|p| {
            let a = u16::from(p[each - 1]);
            let of = |v: u8| (u16::from(v) * a / 255) as u8;
            let (r, g, b) = if each == 4 { (p[0], p[1], p[2]) } else { (p[0], p[0], p[0]) };
            [of(b), of(g), of(r), p[each - 1]]
        });
        Some(Self { w: info.width as usize, h: info.height as usize, px: px.collect() })
    }
}

/// What is chosen now, on one monitor.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Choice {
    pub part: Rect,
    /// It is being drawn.
    pub drawn: bool,
}

/// The rectangle between two corners.
pub fn between(a: (f32, f32), b: (f32, f32)) -> Rect {
    Rect::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

pub fn draw(
    p: &mut Paper,
    (bright, dark): (&Picture, &Picture),
    choice: Option<Choice>,
    edit: bool,
    c: &Config,
    uwc: Rgba,
    all: Rect,
) {
    let color = |n| c.colors.get(n, uwc);
    p.cover(dark, all);
    let (font, pad) = (c.font_size, c.padding);
    let high = (font * 1.4 + pad).round();
    let label = |p: &mut Paper, text: &str, x: f32, y: f32| {
        let w = p.width(text, font).ceil() + 2.0 * pad;
        let at = Rect::new(x.min(all.w - w).max(0.0).round(), y.min(all.h - high).max(0.0).round(), w, high);
        p.fill(at, color(Color::Background));
        p.outline(at, c.border, color(Color::Line));
        p.text(text, Rect { x: at.x + pad, w: w - pad, ..at }, font, color(Color::Text));
    };
    let Some(choice) = choice else { return };
    let part = choice.part.cut(&all);
    p.cover(bright, part);
    p.outline(part, c.border.max(1.0), color(Color::Accent));
    if choice.drawn {
        let px = bright.cut(Rect { h: part.h, ..part }, (all.w, all.h));
        label(p, &format!("{} x {}", px.w, px.h), part.x, part.y + part.h + pad / 2.0);
    } else {
        let help = if edit {
            t!("Drag over a part, or click a window, to draw on it.   Enter: all of it   E: not draw on it   Escape: nothing")
        } else {
            t!("Drag over a part, or click a window.   Enter: all of it   E: draw on it first   Escape: nothing")
        };
        let w = p.width(help, font);
        label(p, help, (all.w - w) / 2.0 - pad, all.h - 3.0 * high);
    }
}

/// The screen as it is, and next to the pointer the color that it is on.
pub fn draw_color(p: &mut Paper, screen: &Picture, on: Option<(Rgba, (f32, f32))>, c: &Config, uwc: Rgba, all: Rect) {
    let color = |n| c.colors.get(n, uwc);
    p.cover(screen, all);
    let Some((is, at)) = on else { return };
    let (font, pad) = (c.font_size, c.padding);
    let (text, high) = (format!("#{:02x}{:02x}{:02x}", is[0], is[1], is[2]), (font * 1.4 + pad).round());
    let w = (p.width(&text, font) + 2.0 * pad).ceil() + high;
    // Below and beside it, or on the other side where the screen ends.
    let beside = |at: f32, size: f32, all: f32| if at + 16.0 + size < all { at + 16.0 } else { at - 16.0 - size };
    let r = Rect::new(beside(at.0, w, all.w).round(), beside(at.1, high, all.h).round(), w, high);
    p.fill(r, color(Color::Background));
    p.fill(Rect { w: high, ..r }, is);
    p.outline(r, c.border.max(1.0), color(Color::Line));
    p.text(&text, Rect::new(r.x + high + pad, r.y, r.w - high - pad, r.h), font, color(Color::Text));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: usize, h: usize) -> Picture {
        let px = (0..w * h).flat_map(|i| [(i as u8).wrapping_mul(10), 0, 0, 255]).collect();
        Picture { w, h, px }
    }

    fn blue(p: &Picture) -> Vec<u8> {
        p.px.chunks(4).map(|p| p[0] / 10).collect()
    }

    #[test]
    fn turning_and_cutting() {
        let p = picture(3, 2); // 0 1 2 / 3 4 5
        assert_eq!(blue(&p.clone().upright(Transform::_180)), [5, 4, 3, 2, 1, 0]);
        let q = p.clone().upright(Transform::_90);
        assert_eq!((q.w, q.h, blue(&q)), (2, 3, vec![3, 0, 4, 1, 5, 2]));
        assert_eq!(q.upright(Transform::_270), p);
        assert_eq!(blue(&p.clone().upright(Transform::Flipped)), [2, 1, 0, 5, 4, 3]);
        // (A monitor of 1.5 by 1, on which a px is half as large.)
        assert_eq!(blue(&p.cut(Rect::new(0.5, 0.5, 9.0, 9.0), (1.5, 1.0))), [4, 5]);
        assert_eq!(p.cut(Rect::new(5.0, 5.0, 1.0, 1.0), (3.0, 2.0)).px.len(), 0);
        assert_eq!(p.color((1.4, 0.9), (1.5, 1.0)), Some([0, 0, 50, 255]));
        assert_eq!((p.color((1.5, 0.0), (1.5, 1.0)), p.color((0.0, 1.0), (1.5, 1.0))), (None, None));
        assert_eq!(p.dark().px[4..8], [5, 0, 0, 255]);
    }

    #[test]
    fn to_png_and_back() {
        let p = picture(5, 4);
        assert_eq!(Picture::from_png(&p.png().unwrap()), Some(p.clone()));
        assert_eq!(Picture::from_png(b"no picture"), None);
        let s = picture(8, 8).small(4, 2);
        assert_eq!((s.w, s.h, s.px.len()), (2, 2, 16));
        assert_eq!(p.small(9, 9), p);
    }

    #[test]
    fn between_corners() {
        assert_eq!(between((5.0, 1.0), (2.0, 4.0)), Rect::new(2.0, 1.0, 3.0, 3.0));
    }
}

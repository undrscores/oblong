//! The canvas as a map: the windows, and what the screen shows of it. Below it the other tags, small.

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};
use crate::uwc::{Monitor, State, Window};

const PAD: f32 = 12.0;
const SMALL: f32 = 72.0; // the height of the row of tags

/// From px of the canvas to px of the map.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fit {
    k: f32,
    x: f32,
    y: f32,
    on: Rect,
}

impl Fit {
    /// All of `things` with some room around them, in the middle of `on`.
    fn new(on: Rect, things: impl Iterator<Item = Rect>) -> Self {
        let far = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let (x0, y0, x1, y1) =
            things.fold(far, |b, r| (b.0.min(r.x), b.1.min(r.y), b.2.max(r.x + r.w), b.3.max(r.y + r.h)));
        if x0 > x1 {
            return Self { k: 1.0, x: on.x, y: on.y, on };
        }
        let (w, h) = ((x1 - x0).max(1.0) * 1.1, (y1 - y0).max(1.0) * 1.1);
        let k = (on.w / w).min(on.h / h);
        Self { k, x: on.x + on.w / 2.0 - (x0 + x1) / 2.0 * k, y: on.y + on.h / 2.0 - (y0 + y1) / 2.0 * k, on }
    }

    fn rect(&self, r: Rect) -> Rect {
        Rect::new(self.x + r.x * self.k, self.y + r.y * self.k, (r.w * self.k).max(3.0), (r.h * self.k).max(3.0))
            .cut(&self.on)
    }

    fn canvas(&self, p: (f32, f32)) -> (f32, f32) {
        ((p.0 - self.x) / self.k, (p.1 - self.y) / self.k)
    }
}

/// Where a window is. (`scale` is about its middle.)
pub fn window(w: &Window) -> Rect {
    let (width, height) = (w.width * w.scale, w.height * w.scale);
    Rect::new(w.x + (w.width - width) / 2.0, w.y + (w.height - height) / 2.0, width, height)
}

fn screen(m: &Monitor) -> Rect {
    let v = m.viewport;
    let z = v.zoom.max(0.001);
    Rect::new(v.x, v.y, m.width / z, m.height / z)
}

/// Where everything is on a map of this size.
pub struct Layout {
    pub fit: Fit,
    /// The number of a tag, and its small map.
    pub tags: Vec<(u32, Rect)>,
}

pub fn layout(s: &State, m: &Monitor, c: &Config, size: (f32, f32)) -> Layout {
    let used: Vec<_> = m.tags.iter().filter(|t| t.active || t.occupied).collect();
    let row = c.canvas.tags && used.len() > 1 && size.1 > 3.0 * SMALL;
    let below = if row { SMALL + PAD } else { 0.0 };
    let big = Rect::new(PAD, PAD, size.0 - 2.0 * PAD, size.1 - 2.0 * PAD - below);
    let things = s.windows_on(m, m.shown()).map(window).chain([screen(m)]);
    let mut tags = Vec::new();
    if row {
        let n = used.len() as f32;
        let w = ((big.w + PAD) / n - PAD).min(SMALL * 16.0 / 9.0);
        let x = (size.0 - (w + PAD) * n + PAD) / 2.0;
        let at = |i: usize| Rect::new(x + (w + PAD) * i as f32, size.1 - PAD - SMALL, w, SMALL);
        tags = used.iter().enumerate().map(|(i, t)| (t.n, at(i))).collect();
    }
    Layout { fit: Fit::new(big, things), tags }
}

/// What a click here is about.
#[derive(PartialEq, Debug)]
pub enum Hit {
    Tag(u32),
    Window(u32),
    Canvas,
}

pub fn hit(s: &State, m: &Monitor, l: &Layout, p: (f32, f32)) -> Option<Hit> {
    if let Some((n, _)) = l.tags.iter().find(|t| t.1.has(p)) {
        return Some(Hit::Tag(*n));
    }
    // (uwc lists windows from the lowest to the highest.)
    let on = s.windows_on(m, m.shown()).filter(|w| l.fit.rect(window(w)).has(p)).last();
    on.map(|w| Hit::Window(w.id)).or(l.fit.on.has(p).then_some(Hit::Canvas))
}

/// The command that brings this place to the middle of the screen.
pub fn go(m: &Monitor, fit: &Fit, p: (f32, f32)) -> String {
    let (x, y) = fit.canvas(p);
    let s = screen(m);
    format!("panto {} {}", (x - s.w / 2.0).round(), (y - s.h / 2.0).round())
}

pub fn draw(
    p: &mut Paper,
    s: &State,
    m: &Monitor,
    c: &Config,
    uwc: Rgba,
    size: (f32, f32),
    fit: Option<Fit>,
    on: Option<(f32, f32)>,
) {
    let color = |n| c.colors.get(n, uwc);
    let all = Rect::new(0.0, 0.0, size.0, size.1);
    p.fill(all, color(Color::Background));
    p.outline(all, c.border, color(Color::Line));
    let mut l = layout(s, m, c, size);
    l.fit = fit.unwrap_or(l.fit);
    let hover = on.and_then(|p| hit(s, m, &l, p));
    let line = c.border.max(1.0);
    for w in s.windows_on(m, m.shown()) {
        let r = l.fit.rect(window(w));
        let edge = match w {
            Window { urgent: true, .. } => Color::Urgent,
            Window { focused: true, .. } => Color::Accent,
            _ => Color::Dim,
        };
        p.fill(r, color(if hover == Some(Hit::Window(w.id)) { Color::Line } else { Color::Background }));
        p.outline(r, line, color(edge));
        let (inside, high) = (r.inside(6.0), c.font_size * 1.3);
        if c.canvas.titles && inside.h >= high && inside.w >= c.font_size * 3.0 {
            let name = if w.app_id.is_empty() { &w.title } else { &w.app_id };
            p.text(name, Rect { h: high, ..inside }, c.font_size, color(Color::Text));
        }
    }
    p.outline(l.fit.rect(screen(m)), 2.0 * line, color(Color::Text));
    for (n, r) in &l.tags {
        let Some(t) = m.tags.iter().find(|t| t.n == *n) else { continue };
        if hover == Some(Hit::Tag(*n)) {
            p.fill(*r, color(Color::Line));
        }
        let windows: Vec<_> = s.windows_on(m, t.bit()).map(window).collect();
        // (Below its name.)
        let (inside, high) = (r.inside(4.0), c.font_size * 1.4);
        let ground = Rect::new(inside.x, r.y + high, inside.w, (r.h - 4.0 - high).max(1.0));
        let fit = Fit::new(ground, windows.iter().copied());
        for w in windows {
            let w = fit.rect(w);
            p.fill(w, color(Color::Background));
            p.outline(w, line, color(Color::Dim));
        }
        let edge = if t.active {
            Color::Accent
        } else if t.urgent {
            Color::Urgent
        } else {
            Color::Line
        };
        p.outline(*r, line, color(edge));
        // Its name on a ground of its own: windows are under it.
        let (label, size) = (t.label(), c.font_size);
        let w = (p.width(&label, size) + 8.0).min(r.w);
        let ground = if t.active { Color::Accent } else { Color::Background };
        p.fill(Rect::new(r.x + line, r.y + line, w, size * 1.4).cut(r), color(ground));
        p.text(&label, Rect::new(r.x + line + 4.0, r.y + line, w - 8.0, size * 1.4), size, color(Color::Text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        serde_json::from_str(
            r#"{"monitors": [{"name": "A", "width": 1000, "height": 500, "viewport": {"x": 0, "y": 0, "zoom": 1},
                "tags": [{"n": 1, "active": true, "occupied": true}, {"n": 2, "occupied": true}, {"n": 3}]}],
            "windows": [
                {"id": 7, "x": 0, "y": 0, "width": 400, "height": 300, "scale": 1, "monitor": "A", "tags": 1},
                {"id": 8, "x": 100, "y": 0, "width": 400, "height": 300, "scale": 0.5, "monitor": "A", "tags": 1},
                {"id": 9, "x": 9000, "y": 0, "width": 400, "height": 300, "scale": 1, "monitor": "A", "tags": 2}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_place_on_the_map_is_the_place_on_the_canvas() {
        let (s, c) = (state(), Config::default());
        let m = &s.monitors[0];
        let l = layout(&s, m, &c, (720.0, 440.0));
        let at = |x: f32, y: f32| (l.fit.x + x * l.fit.k, l.fit.y + y * l.fit.k);
        assert_eq!(go(m, &l.fit, at(700.0, 100.0)), "panto 200 -150");
        assert_eq!(hit(&s, m, &l, at(50.0, 50.0)), Some(Hit::Window(7)));
        assert_eq!(hit(&s, m, &l, at(300.0, 150.0)), Some(Hit::Window(8)), "the one on top, where it is drawn");
        assert_eq!(hit(&s, m, &l, at(120.0, 20.0)), Some(Hit::Window(7)), "it is scaled about its middle");
        assert_eq!(hit(&s, m, &l, at(900.0, 400.0)), Some(Hit::Canvas));
        assert_eq!(l.tags.iter().map(|t| t.0).collect::<Vec<_>>(), [1, 2], "not the empty one");
        let r = l.tags[1].1;
        assert_eq!(hit(&s, m, &l, (r.x + 5.0, r.y + 5.0)), Some(Hit::Tag(2)));
        assert_eq!(hit(&s, m, &l, (2.0, 2.0)), None);
    }
}

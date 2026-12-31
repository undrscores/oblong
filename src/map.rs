//! The canvas as a map: the windows, the places that have a name or a number, and what the screen shows of it. Below it
//! the other tags, small.

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};
use crate::uwc::{Bookmark, Monitor, State, Viewport, Window, Zone};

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

    /// Of something on the canvas, on the map: also when only a part of it is on that.
    pub fn middle(&self, r: Rect) -> (f32, f32) {
        let (x, y) = middle(r);
        (self.x + x * self.k, self.y + y * self.k)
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

/// What a monitor shows with this view.
fn seen(m: &Monitor, v: Viewport) -> Rect {
    let z = v.zoom.max(0.001);
    Rect::new(v.x, v.y, m.width / z, m.height / z)
}

fn screen(m: &Monitor) -> Rect {
    seen(m, m.viewport)
}

/// Whether some of a window is on the screen.
pub fn shows(m: &Monitor, w: &Window) -> bool {
    let (s, w) = (screen(m), window(w));
    w.x < s.x + s.w && s.x < w.x + w.w && w.y < s.y + s.h && s.y < w.y + w.h
}

fn zone(z: &Zone) -> Rect {
    Rect::new(z.x, z.y, z.width, z.height)
}

fn bookmarks(m: &Monitor) -> impl Iterator<Item = &Bookmark> {
    m.tags.iter().filter(|t| t.active).flat_map(|t| &t.bookmarks)
}

fn middle(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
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
    let spot = |b: &Bookmark| {
        let (x, y) = middle(seen(m, b.view));
        Rect::new(x, y, 1.0, 1.0)
    };
    let things = s.windows_on(m, m.shown()).map(window).chain([screen(m)]);
    let things = things.chain(s.zones_on(m.shown()).map(zone)).chain(bookmarks(m).map(spot));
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
#[derive(Clone, PartialEq, Debug)]
pub enum Hit {
    Tag(u32),
    Window(u32),
    Zone(String),
    Bookmark(u32),
    Canvas,
}

impl Hit {
    /// uwc's command to go there. (The canvas: `go`.)
    pub fn command(&self) -> Option<String> {
        match self {
            Self::Tag(n) => Some(format!("view {n}")),
            Self::Window(id) => Some(format!("focus {id}")),
            Self::Zone(name) => Some(format!("zone goto {name}")),
            Self::Bookmark(n) => Some(format!("bookmark goto {n}")),
            Self::Canvas => None,
        }
    }
}

/// The name of a zone, on its corner. (As wide as letters usually are: it is asked without a font at hand.)
fn label(fit: &Fit, z: &Zone, font: f32) -> Rect {
    let r = fit.rect(zone(z));
    Rect::new(r.x, r.y, z.name.chars().count() as f32 * font * 0.62 + 10.0, font * 1.4).cut(&fit.on)
}

/// The number of a bookmark, in the middle of what it shows.
fn flag(fit: &Fit, m: &Monitor, b: &Bookmark, font: f32) -> Rect {
    let ((x, y), size) = (fit.middle(seen(m, b.view)), font * 1.5);
    Rect::new(x - size / 2.0, y - size / 2.0, size, size).cut(&fit.on)
}

pub fn hit(s: &State, m: &Monitor, l: &Layout, font: f32, p: (f32, f32)) -> Option<Hit> {
    if let Some(n) = tag_at(l, p) {
        return Some(Hit::Tag(n));
    }
    if let Some(b) = bookmarks(m).filter(|b| flag(&l.fit, m, b, font).has(p)).last() {
        return Some(Hit::Bookmark(b.n));
    }
    // (uwc lists windows from the lowest to the highest.)
    let on = s.windows_on(m, m.shown()).filter(|w| l.fit.rect(window(w)).has(p)).last();
    if let Some(w) = on {
        return Some(Hit::Window(w.id));
    }
    let named = s.zones_on(m.shown()).filter(|z| label(&l.fit, z, font).has(p)).last();
    named.map(|z| Hit::Zone(z.name.clone())).or(l.fit.on.has(p).then_some(Hit::Canvas))
}

pub fn tag_at(l: &Layout, p: (f32, f32)) -> Option<u32> {
    l.tags.iter().find(|t| t.1.has(p)).map(|t| t.0)
}

/// The map in the bar, so small that only where things are can be seen.
#[derive(Clone, PartialEq, Debug)]
pub struct Small {
    pub size: (f32, f32),
    /// Whether it has the keyboard.
    pub windows: Vec<(Rect, bool)>,
    pub screen: Rect,
}

/// None: there is no window on the canvas of the tags that show.
pub fn small(s: &State, m: &Monitor, high: f32) -> Option<Small> {
    let size = ((high * 2.5).round(), high);
    let windows: Vec<_> = s.windows_on(m, m.shown()).collect();
    if windows.is_empty() {
        return None;
    }
    let all = Rect::new(0.0, 0.0, size.0, size.1);
    let fit = Fit::new(all, windows.iter().map(|w| window(w)).chain([screen(m)]));
    // Whole px: it is drawn again only when something is seen to move.
    let whole = |r: Rect| {
        let r = fit.rect(r);
        Rect::new(r.x.round(), r.y.round(), r.w.round().max(4.0), r.h.round().max(3.0)).cut(&all)
    };
    let each = windows.iter().map(|w| (whole(window(w)), w.focused));
    Some(Small { size, windows: each.collect(), screen: whole(screen(m)) })
}

/// The places that Tab goes through: windows from left to right, then those with a name or a number.
pub fn places(s: &State, m: &Monitor) -> Vec<Hit> {
    let mut windows: Vec<_> = s.windows_on(m, m.shown()).collect();
    windows.sort_by(|a, b| (a.x, a.y).partial_cmp(&(b.x, b.y)).unwrap_or(std::cmp::Ordering::Equal));
    let zones = s.zones_on(m.shown()).map(|z| Hit::Zone(z.name.clone()));
    let windows = windows.into_iter().map(|w| Hit::Window(w.id));
    windows.chain(zones).chain(bookmarks(m).map(|b| Hit::Bookmark(b.n))).collect()
}

/// The command that brings this place to the middle of the screen.
pub fn go(m: &Monitor, fit: &Fit, p: (f32, f32)) -> String {
    let (x, y) = fit.canvas(p);
    let s = screen(m);
    format!("panto {} {}", (x - s.w / 2.0).round(), (y - s.h / 2.0).round())
}

/// The command that moves a window from where it `was` by as much as the pointer went.
pub fn carry(id: u32, was: (f32, f32), fit: &Fit, from: (f32, f32), to: (f32, f32)) -> String {
    let ((x0, y0), (x1, y1)) = (fit.canvas(from), fit.canvas(to));
    format!("move {id} {} {}", (was.0 + x1 - x0).round(), (was.1 + y1 - y0).round())
}

/// What there is to see besides what uwc says.
#[derive(Default)]
pub struct Look<'a> {
    /// The map stays as it is while something is dragged.
    pub fit: Option<Fit>,
    /// Under the pointer, or chosen with the keyboard.
    pub chosen: Option<Hit>,
    /// The name of a new zone, while it is typed.
    pub naming: Option<&'a str>,
}

pub fn draw(p: &mut Paper, s: &State, m: &Monitor, c: &Config, uwc: Rgba, size: (f32, f32), look: &Look) {
    let color = |n| c.colors.get(n, uwc);
    let all = Rect::new(0.0, 0.0, size.0, size.1);
    p.fill(all, color(Color::Background));
    p.outline(all, c.border, color(Color::Line));
    let mut l = layout(s, m, c, size);
    l.fit = look.fit.unwrap_or(l.fit);
    let (line, font) = (c.border.max(1.0), c.font_size);
    let ground = |on: Hit| color(if look.chosen.as_ref() == Some(&on) { Color::Line } else { Color::Background });
    // Under the windows, like on the canvas.
    for z in s.zones_on(m.shown()) {
        p.outline(l.fit.rect(zone(z)), line, color(Color::Line));
        let r = label(&l.fit, z, font);
        p.fill(r, ground(Hit::Zone(z.name.clone())));
        p.text(&z.name, Rect { x: r.x + 5.0, w: r.w - 5.0, ..r }, font, color(Color::Dim));
    }
    for w in s.windows_on(m, m.shown()) {
        let r = l.fit.rect(window(w));
        let edge = match w {
            Window { urgent: true, .. } => Color::Urgent,
            Window { focused: true, .. } => Color::Accent,
            _ => Color::Dim,
        };
        p.fill(r, ground(Hit::Window(w.id)));
        p.outline(r, line, color(edge));
        let (inside, high) = (r.inside(6.0), font * 1.3);
        if c.canvas.titles && inside.h >= high && inside.w >= font * 3.0 {
            let name = if w.app_id.is_empty() { &w.title } else { &w.app_id };
            p.text(name, Rect { h: high, ..inside }, font, color(Color::Text));
            if inside.h >= 2.0 * high && *name != w.title {
                p.text(&w.title, Rect { y: inside.y + high, h: high, ..inside }, font, color(Color::Dim));
            }
        }
    }
    for b in bookmarks(m) {
        let r = flag(&l.fit, m, b, font);
        p.fill(r, ground(Hit::Bookmark(b.n)));
        p.outline(r, line, color(Color::Dim));
        let n = b.n.to_string();
        let w = p.width(&n, font);
        p.text(&n, Rect { x: r.x + (r.w - w) / 2.0, w: w + 1.0, ..r }, font, color(Color::Text));
    }
    p.outline(l.fit.rect(screen(m)), 2.0 * line, color(Color::Text));
    for (n, r) in &l.tags {
        let Some(t) = m.tags.iter().find(|t| t.n == *n) else { continue };
        p.fill(*r, ground(Hit::Tag(*n)));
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
        p.text(&label, Rect::new(r.x + line + 4.0, r.y + line, w - 8.0, size * 1.4), size, c.colors.on(ground, uwc));
    }
    if let Some(name) = look.naming {
        let r = Rect::new(PAD, PAD, size.0 - 2.0 * PAD, font * 1.4 + 2.0 * c.padding);
        p.fill(r, color(Color::Background));
        p.outline(r, line, color(Color::Accent));
        let inside = Rect::new(r.x + c.padding, r.y, r.w - 2.0 * c.padding, r.h);
        let hint = t!("Name of what the screen shows now: ");
        let w = p.width(hint, font);
        p.text(hint, inside, font, color(Color::Dim));
        let typed = Rect { x: inside.x + w, w: (inside.w - w).max(0.0), ..inside };
        p.text(name, typed, font, color(Color::Text));
        let at = (typed.x + p.width(name, font) + 1.0).min(inside.x + inside.w);
        p.fill(Rect::new(at, r.y + c.padding, 2.0, font * 1.4), color(Color::Text));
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
        assert_eq!(hit(&s, m, &l, 14.0, at(50.0, 50.0)), Some(Hit::Window(7)));
        assert_eq!(hit(&s, m, &l, 14.0, at(300.0, 150.0)), Some(Hit::Window(8)), "the one on top, where it is drawn");
        assert_eq!(hit(&s, m, &l, 14.0, at(120.0, 20.0)), Some(Hit::Window(7)), "it is scaled about its middle");
        assert_eq!(hit(&s, m, &l, 14.0, at(900.0, 400.0)), Some(Hit::Canvas));
        assert_eq!(l.tags.iter().map(|t| t.0).collect::<Vec<_>>(), [1, 2], "not the empty one");
        let r = l.tags[1].1;
        assert_eq!(hit(&s, m, &l, 14.0, (r.x + 5.0, r.y + 5.0)), Some(Hit::Tag(2)));
        assert_eq!(hit(&s, m, &l, 14.0, (2.0, 2.0)), None);
    }
    #[test]
    fn the_small_one_has_every_window_and_the_screen() {
        let mut s = state();
        s.windows[1].x = 3000.0;
        let small = small(&s, &s.monitors[0], 18.0).unwrap();
        assert_eq!((small.size, small.windows.len()), ((45.0, 18.0), 2), "not that of another tag");
        assert!(small.windows[1].0.x > small.screen.x + small.screen.w, "that one is off the screen, to the right");
        let all = Rect::new(0.0, 0.0, 45.0, 18.0);
        assert!(small.windows.iter().map(|w| w.0).chain([small.screen]).all(|r| r.cut(&all) == r));
        s.windows.clear();
        assert_eq!(super::small(&s, &s.monitors[0], 18.0), None);
    }

    #[test]
    fn places_with_a_name_or_a_number() {
        let (mut s, c) = (state(), Config::default());
        s.zones = serde_json::from_str(
            r#"[{"name": "my mail", "tag": 1, "x": -2000, "y": 0, "width": 1000, "height": 500, "saved": true},
                {"name": "there", "tag": 2, "x": 0, "y": 0, "width": 1000, "height": 500, "saved": false}]"#,
        )
        .unwrap();
        s.monitors[0].tags[0].bookmarks = serde_json::from_str(r#"[{"n": 3, "x": 2000, "y": 0, "zoom": 1}]"#).unwrap();
        let m = &s.monitors[0];
        let l = layout(&s, m, &c, (720.0, 440.0));
        let at = |x: f32, y: f32| (l.fit.x + x * l.fit.k, l.fit.y + y * l.fit.k);
        let name = at(-2000.0, 0.0);
        assert_eq!(hit(&s, m, &l, 14.0, (name.0 + 4.0, name.1 + 4.0)), Some(Hit::Zone("my mail".into())));
        assert_eq!(hit(&s, m, &l, 14.0, at(-1100.0, 400.0)), Some(Hit::Canvas), "only on its name");
        assert_eq!(hit(&s, m, &l, 14.0, at(2500.0, 250.0)), Some(Hit::Bookmark(3)));
        let zone = Hit::Zone("my mail".into());
        assert_eq!(places(&s, m), [Hit::Window(7), Hit::Window(8), zone.clone(), Hit::Bookmark(3)], "of this tag");
        assert_eq!(zone.command().as_deref(), Some("zone goto my mail"));
        assert_eq!(carry(7, (10.0, 20.0), &l.fit, at(50.0, 50.0), at(150.0, 40.0)), "move 7 110 10");
    }
}

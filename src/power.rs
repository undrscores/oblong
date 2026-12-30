//! The power menu: a list of words. What they do is in shell/power.rs.

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};

/// What it can have without `custom`, as the config calls it and as it is on the screen.
pub const ITEMS: [(&str, &str); 4] =
    [("lock", "Lock"), ("log-out", "Log out"), ("restart", "Restart"), ("shut-down", "Shut down")];

pub fn label(name: &str) -> &str {
    ITEMS.iter().find(|i| i.0 == name).map_or(name, |i| crate::words::get(i.1))
}

fn place(i: usize, c: &Config) -> Rect {
    let (b, high) = (c.border.ceil(), (c.font_size * 2.6).round());
    Rect::new(b, b + i as f32 * high, c.power.width - 2.0 * b, high)
}

pub fn size(c: &Config) -> (u32, u32) {
    (c.power.width as u32, (place(c.power.show.len(), c).y + c.border.ceil()) as u32)
}

pub fn at(p: (f32, f32), c: &Config) -> Option<usize> {
    (0..c.power.show.len()).find(|i| place(*i, c).has(p))
}

pub fn draw(p: &mut Paper, at: usize, c: &Config, uwc: Rgba, size: Rect) {
    p.fill(size, c.colors.get(Color::Background, uwc));
    for (i, name) in c.power.show.iter().enumerate() {
        let r = place(i, c);
        if i == at {
            p.fill(r, c.colors.get(Color::Line, uwc));
        }
        let inside = Rect::new(r.x + c.padding, r.y, r.w - 2.0 * c.padding, r.h);
        p.text(label(name), inside, c.font_size, c.colors.get(Color::Text, uwc));
    }
    p.outline(size, c.border, c.colors.get(Color::Line, uwc));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_where() {
        let c = Config::default();
        let (w, h) = size(&c);
        assert_eq!((at((9.0, 5.0), &c), at((9.0, h as f32 - 5.0), &c)), (Some(0), Some(c.power.show.len() - 1)));
        assert_eq!((at((9.0, 0.0), &c), at((w as f32, 9.0), &c)), (None, None));
        assert_eq!((label("shut-down"), label("mine")), ("Shut down", "mine"));
    }
}

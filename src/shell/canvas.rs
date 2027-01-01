//! The map of the canvas: what the pointer and the keyboard do on it.

use super::*;
use crate::map::{Fit, Hit, Look};

/// A press on the map that has not ended yet.
struct Drag {
    fit: Fit,
    from: (f32, f32),
    hit: Option<Hit>,
    /// Where the window that is held was.
    was: (f32, f32),
    moved: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Naming {
    Zone,
    Preset,
}

impl Naming {
    fn hint(self) -> &'static str {
        match self {
            Self::Zone => t!("Name of what the screen shows now: "),
            Self::Preset => t!("Save all windows and places as: "),
        }
    }
}

pub(super) struct Map {
    pub output: String,
    pub used: Instant,
    drag: Option<Drag>,
    /// With the keyboard.
    chosen: Option<Hit>,
    /// The name of a new zone or preset, while it is typed.
    naming: Option<(Naming, String)>,
}

impl Map {
    pub fn look(&self, s: &State, m: &Monitor, c: &Config, size: (f32, f32), on: Option<(f32, f32)>) -> Look<'_> {
        let held = self.drag.as_ref().filter(|d| d.moved);
        let mut l = map::layout(s, m, c, size);
        let fit = held.map(|d| d.fit);
        l.fit = fit.unwrap_or(l.fit);
        let under = on.and_then(|p| map::hit(s, m, &l, c.font_size, p)).filter(|h| *h != Hit::Canvas);
        let chosen = match held {
            // What is held, unless it can be let go of on a tag.
            Some(Drag { hit: Some(w @ Hit::Window(_)), .. }) => {
                under.filter(|h| matches!(h, Hit::Tag(_))).or(Some(w.clone()))
            }
            Some(_) => None,
            None => self.chosen.clone().or(under),
        };
        Look { fit, chosen, naming: self.naming.as_ref().map(|n| (n.0.hint(), &*n.1)) }
    }
}

impl Shell {
    pub(super) fn toggle_map(&mut self, output: &str) {
        let was = self.map.take();
        self.close_all();
        if was.is_none() {
            let (output, used) = (output.into(), Instant::now());
            self.map = Some(Map { output, used, drag: None, chosen: None, naming: None });
        }
    }

    fn map_size(&self) -> (f32, f32) {
        (self.config.canvas.width, self.config.canvas.height)
    }

    pub(super) fn map_moved(&mut self, p: (f32, f32)) {
        let size = self.map_size();
        let Some(map) = &mut self.map else { return };
        map.used = Instant::now();
        map.chosen = None;
        let Some(drag) = &mut map.drag else { return };
        drag.moved |= (p.0 - drag.from.0).abs().max((p.1 - drag.from.1).abs()) > 4.0;
        let Some(m) = self.state.monitor(&map.output).filter(|_| drag.moved) else { return };
        match drag.hit {
            Some(Hit::Tag(_)) | None => (),
            Some(Hit::Window(id)) => {
                // On another tag it is let go of there: until then it is where it was.
                let l = map::layout(&self.state, m, &self.config, size);
                let to = if map::tag_at(&l, p).is_some() { drag.from } else { p };
                self.uwc.send(&map::carry(id, drag.was, &drag.fit, drag.from, to));
            }
            _ => self.uwc.send(&map::go(m, &drag.fit, p)),
        }
    }

    pub(super) fn map_button(&mut self, output: &str, p: (f32, f32), left: bool, down: bool) {
        let size = self.map_size();
        let (Some(m), Some(map)) = (self.state.monitor(output), &mut self.map) else { return };
        map.used = Instant::now();
        let l = map::layout(&self.state, m, &self.config, size);
        if down {
            // (With the right button it is always the view that moves: windows may lie everywhere.)
            let hit = map::hit(&self.state, m, &l, self.config.font_size, p);
            let hit = hit.map(|h| if left { h } else { Hit::Canvas });
            let held = |w: &&crate::uwc::Window| hit == Some(Hit::Window(w.id));
            let was = self.state.windows.iter().find(held).map_or((0.0, 0.0), |w| (w.x, w.y));
            map.drag = Some(Drag { fit: l.fit, from: p, hit, was, moved: false });
            return;
        }
        let Some(drag) = map.drag.take() else { return };
        // (The map fits itself around the windows again.)
        self.panels.iter_mut().filter(|p| p.kind == Kind::Canvas).for_each(|p| p.dirty = true);
        match drag.hit {
            Some(Hit::Window(id)) if drag.moved => {
                if let Some(n) = map::tag_at(&l, p) {
                    self.uwc.send(&format!("send {id} {n}"));
                }
            }
            _ if drag.moved => (),
            Some(Hit::Canvas) => self.uwc.send(&map::go(m, &drag.fit, p)),
            Some(hit) => self.map_go(&hit),
            None => (),
        }
    }

    /// Go there. The map has done what it is for then, except for tags, which it shows too.
    fn map_go(&mut self, to: &Hit) {
        if let Some(c) = to.command() {
            self.uwc.send(&c);
        }
        if !matches!(to, Hit::Tag(_)) {
            self.map = None;
        }
    }

    fn map_step(&mut self, by: isize) {
        let Some(map) = &mut self.map else { return };
        let Some(m) = self.state.monitor(&map.output) else { return };
        let all = map::places(&self.state, m);
        let focused = || {
            let w = self.state.windows.iter().find(|w| w.focused)?;
            all.iter().position(|h| *h == Hit::Window(w.id))
        };
        let now = map.chosen.as_ref().map_or_else(focused, |c| all.iter().position(|h| h == c));
        let n = all.len() as isize;
        let next = now.map_or(if by > 0 { 0 } else { n - 1 }, |i| (i as isize + by).rem_euclid(n.max(1)));
        map.chosen = all.into_iter().nth(next.max(0) as usize);
    }

    pub(super) fn map_key(&mut self, e: &KeyEvent) {
        let held = self.modifiers;
        let Some(map) = &mut self.map else { return };
        map.used = Instant::now();
        self.panels.iter_mut().filter(|p| p.kind == Kind::Canvas).for_each(|p| p.dirty = true);
        if let Some((what, name)) = &mut map.naming {
            match e.keysym {
                Keysym::Escape => map.naming = None,
                Keysym::BackSpace => drop(name.pop()),
                Keysym::Return | Keysym::KP_Enter => {
                    let (what, name) = (*what, name.trim().to_string());
                    map.naming = None;
                    match what {
                        _ if name.is_empty() => (),
                        Naming::Zone => self.uwc.send(&format!("zone save {name}")),
                        Naming::Preset => {
                            if let Err(e) = self.preset(crate::presets::Do::Save(name)) {
                                self.say(e);
                            }
                        }
                    }
                }
                _ if held.ctrl || held.alt || held.logo => (),
                _ => {
                    let text = e.utf8.iter().flat_map(|t| t.chars()).filter(|c| !c.is_control());
                    name.extend(text.take(60usize.saturating_sub(name.chars().count())));
                }
            }
            return;
        }
        let pan = |x: i32, y: i32| Some(format!("pan {} {}", x * 200, y * 200));
        // (There are two directions more here: Tab goes from one to the next, the others move the view.)
        let tab = matches!(e.keysym, Keysym::Tab | Keysym::ISO_Left_Tab);
        let command = match key(e.keysym, held, false) {
            Some(Key::Close) => return self.map = None,
            Some(Key::Choose) => {
                return match map.chosen.take() {
                    Some(to) => self.map_go(&to),
                    None => self.map = None,
                };
            }
            Some(Key::Next) if tab => return self.map_step(1),
            Some(Key::Previous) if tab => return self.map_step(-1),
            Some(Key::Left) => pan(-1, 0),
            Some(Key::Right) => pan(1, 0),
            Some(Key::Previous) => pan(0, -1),
            Some(Key::Next) => pan(0, 1),
            Some(Key::Remove) => match map.chosen.take() {
                Some(Hit::Zone(name)) if self.state.zones.iter().any(|z| z.saved && z.name == name) => {
                    Some(format!("zone remove {name}"))
                }
                Some(Hit::Zone(name)) => return self.say(t!("the zone {} is in uwc's config", name)),
                other => {
                    map.chosen = other;
                    None
                }
            },
            _ if e.keysym == Keysym::a => Some("overview".into()),
            _ if e.keysym == Keysym::z => {
                map.naming = Some((Naming::Zone, String::new()));
                None
            }
            _ if e.keysym == Keysym::s => {
                map.naming = Some((Naming::Preset, String::new()));
                None
            }
            _ if e.keysym == Keysym::p => {
                let output = map.output.clone();
                return self.toggle_presets(&output);
            }
            // (With Alt a bookmark, as in uwc itself.)
            _ => {
                let digit = e.keysym.key_char().and_then(|c| c.to_digit(10)).filter(|n| *n > 0);
                digit.map(|n| if held.alt || held.ctrl { format!("bookmark goto {n}") } else { format!("view {n}") })
            }
        };
        if let Some(c) = command {
            self.uwc.send(&c);
        }
    }

    pub(super) fn map_json(&self) -> serde_json::Value {
        let Some(map) = &self.map else { return serde_json::Value::Null };
        let Some(m) = self.state.monitor(&map.output) else { return serde_json::Value::Null };
        let l = map::layout(&self.state, m, &self.config, self.map_size());
        let windows = self.state.windows_on(m, m.shown()).map(|w| (w.id.to_string(), l.fit.middle(map::window(w))));
        let tags = l.tags.iter().map(|(n, r)| (n.to_string(), (r.x + r.w / 2.0, r.y + r.h / 2.0)));
        let places: Vec<_> = map::places(&self.state, m).iter().map(|h| format!("{h:?}")).collect();
        serde_json::json!({ "chosen": map.chosen.as_ref().map(|h| format!("{h:?}")), "naming": map.naming.as_ref().map(|n| &n.1),
            "places": places,
            "windows": windows.collect::<HashMap<_, _>>(), "tags": tags.collect::<HashMap<_, _>>() })
    }
}

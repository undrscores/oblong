//! The power menu, and the questions of polkit: what keys and clicks do there.

use super::*;
use crate::draw::Paper;
use crate::entry::Entry;
use crate::pam::Said;
use crate::polkit::{self, Asked, Event};
use crate::power;

/// A question that nobody answers is answered with no.
const PATIENCE: Duration = Duration::from_secs(120);

pub(super) struct Menu {
    pub output: String,
    pub used: Instant,
    pub at: usize,
}

pub(super) struct Question {
    it: Asked,
    pub output: String,
    pub entry: Entry,
}

/// How wide a question is, in letters or so.
const WIDE: f32 = 34.0;

impl Shell {
    pub(super) fn toggle_power(&mut self, output: &str) {
        let was = self.power.take();
        self.close_all();
        if was.is_none() {
            self.power = Some(Menu { output: output.into(), used: Instant::now(), at: 0 });
        }
    }

    pub(super) fn power_key(&mut self, key: Keysym) {
        let n = self.config.power.show.len();
        let Some(m) = &mut self.power else { return };
        m.used = Instant::now();
        match key {
            Keysym::Escape => self.power = None,
            Keysym::Up | Keysym::k | Keysym::ISO_Left_Tab => m.at = m.at.checked_sub(1).unwrap_or(n - 1),
            Keysym::Down | Keysym::j | Keysym::Tab => m.at = (m.at + 1) % n,
            Keysym::Return | Keysym::KP_Enter => {
                let at = m.at;
                self.power_choose(at);
            }
            _ => (),
        }
        self.dirty(Kind::Power);
    }

    pub(super) fn power_moved(&mut self, p: (f32, f32)) {
        if let (Some(i), Some(m)) = (power::at(p, &self.config), &mut self.power) {
            (m.at, m.used) = (i, Instant::now());
            self.dirty(Kind::Power);
        }
    }

    pub(super) fn power_button(&mut self, p: (f32, f32)) {
        if let Some(i) = power::at(p, &self.config) {
            self.power_choose(i);
        }
    }

    fn power_choose(&mut self, i: usize) {
        self.power = None;
        let Some(name) = self.config.power.show.get(i).cloned() else { return };
        let failed = self.idle.failed.clone();
        match name.as_str() {
            "lock" => self.lock(),
            "log-out" => self.uwc.send("quit"),
            "restart" => crate::session::end("Reboot", failed),
            "shut-down" => crate::session::end("PowerOff", failed),
            _ => {
                if let Some(run) = self.config.power.custom.get(&name).cloned() {
                    self.act(Action::Run(run), "");
                }
            }
        }
    }

    // ---- programs that need more rights --------------------------------------------------------

    pub fn polkit(&mut self, e: Event) {
        match e {
            Event::Ask(it) => {
                if self.questions.is_empty() {
                    self.close_all();
                }
                self.questions.push(Question { it: *it, output: self.state.selmon.clone(), entry: Entry::new() });
            }
            Event::Cancel(cookie) => {
                self.questions.iter().filter(|q| q.it.cookie == cookie).for_each(|q| q.it.refuse());
                self.questions.retain(|q| q.it.cookie != cookie);
            }
            Event::Ready => self.polkit = true,
            Event::Gone => {
                self.polkit = false;
                self.questions.clear();
            }
        }
        self.dirty(Kind::Password);
    }

    /// About the question with this cookie.
    pub fn checked(&mut self, cookie: &str, s: Said) {
        let Some(i) = self.questions.iter().position(|q| q.it.cookie == cookie) else { return };
        if matches!(s, Said::Right) {
            self.questions.remove(i).it.done();
        } else {
            self.questions[i].entry.said(s);
        }
        self.dirty(Kind::Password);
    }

    pub(super) fn password_key(&mut self, e: &KeyEvent) {
        self.dirty(Kind::Password);
        if e.keysym == Keysym::Escape {
            return self.refuse();
        }
        let Some(q) = self.questions.first_mut() else { return };
        let Some((typed, answers)) = q.entry.key(e, self.modifiers) else { return };
        let (user, cookie, to) = (q.it.user.clone(), q.it.cookie.clone(), self.checks.clone());
        std::thread::spawn(move || {
            let say = |s| {
                if let Some(to) = &to {
                    let _ = to.send((cookie.clone(), s));
                }
            };
            polkit::check(&user, &cookie, typed, &say, &answers);
        });
    }

    fn refuse(&mut self) {
        if !self.questions.is_empty() {
            self.questions.remove(0).it.refuse();
        }
    }

    /// The question that shows, as lines: what it is about, and what is dim below that.
    fn question(&mut self) -> Option<(Vec<String>, String, String)> {
        let scale = self.panels.iter().find(|p| p.kind == Kind::Password).map_or(1.0, |p| p.scale);
        let q = self.questions.first()?;
        let font = self.config.font_size;
        let lines = self.fonts.wrap(&q.it.message, font, scale, font * WIDE, 6);
        let from = [q.it.program.as_str(), q.it.action.as_str()];
        let from = from.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("   ");
        let hint =
            if q.it.own { "your password".into() } else { format!("the password of {}", q.it.user.to_string_lossy()) };
        Some((lines, from, hint))
    }

    /// Where it is and how big.
    pub(super) fn password_size(&mut self, now: Instant, wake: &mut Wake) -> Option<(String, (u32, u32))> {
        if self.questions.first().is_some_and(|q| now >= q.entry.used + PATIENCE) {
            self.refuse();
        }
        let q = self.questions.first_mut()?;
        wake.at(q.entry.used + PATIENCE);
        let (forgot, next) = q.entry.forget(now);
        if let Some(t) = next {
            wake.at(t);
        }
        if self.state.monitor(&q.output).is_none() {
            q.output = self.state.selmon.clone();
        }
        let output = q.output.clone();
        if forgot {
            self.dirty(Kind::Password);
        }
        let (lines, ..) = self.question()?;
        let c = &self.config;
        let edge = 2.0 * (c.padding * 1.5 + c.border.ceil());
        let rows = lines.len() as f32 + 1.0 + 0.5 + 2.0;
        let size = (c.font_size * WIDE + edge, rows * (c.font_size * 1.6).round() + edge);
        Some((output, (size.0 as u32, size.1.ceil() as u32)))
    }

    pub(super) fn password_look(&mut self) -> Option<PasswordLook> {
        let (lines, from, hint) = self.question()?;
        Some(PasswordLook { lines, from, hint, entry: self.questions.first()?.entry.look() })
    }

    pub(super) fn password_json(&self) -> serde_json::Value {
        let Some(q) = self.questions.first() else { return serde_json::Value::Null };
        let e = q.entry.look();
        serde_json::json!({ "message": q.it.message, "action": q.it.action, "program": q.it.program,
            "user": q.it.user.to_string_lossy(), "letters": e.typed, "note": e.note })
    }
}

pub(super) struct PasswordLook {
    lines: Vec<String>,
    from: String,
    hint: String,
    entry: crate::entry::Look,
}

impl PasswordLook {
    pub fn draw(&self, p: &mut Paper, c: &Config, uwc: Rgba, size: Rect) {
        let color = |n| c.colors.get(n, uwc);
        p.fill(size, color(Color::Background));
        p.outline(size, c.border.max(1.0), color(Color::Accent));
        let line = (c.font_size * 1.6).round();
        let mut r = Rect { h: line, ..size.inside(c.padding * 1.5 + c.border.ceil()) };
        for l in &self.lines {
            p.text(l, r, c.font_size, color(Color::Text));
            r.y += line;
        }
        p.text(&self.from, r, c.font_size, color(Color::Dim));
        r.y += line * 1.5;
        self.entry.draw(p, Rect { h: 2.0 * line, ..r }, &self.hint, c, uwc);
    }
}

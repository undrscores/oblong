//! Where a password is typed: a square for each letter, and what the other side says. For the lock screen and for
//! programs that need more rights.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

use crate::config::{Color, Config, Rgba};
use crate::draw::{Paper, Rect};
use crate::pam::{Said, Secret};

/// What was typed is forgotten after this, and what it said.
const FORGET: Duration = Duration::from_secs(15);

pub struct Entry {
    typed: Secret,
    /// Of the last key.
    pub used: Instant,
    /// Somebody is thinking about what was typed; further answers go here.
    asking: Option<mpsc::Sender<Secret>>,
    /// What they want now.
    asks: String,
    /// What they said, and whether that is bad.
    note: Option<(String, bool)>,
}

/// What was typed has to be checked: that, and where to get further answers.
pub type Check = (Secret, mpsc::Receiver<Secret>);

impl Entry {
    pub fn new() -> Self {
        Self { typed: Secret::new(), used: Instant::now(), asking: None, asks: String::new(), note: None }
    }

    /// With something in it already.
    pub fn with(text: &str) -> Self {
        let mut e = Self::new();
        text.chars().for_each(|c| e.typed.push(c));
        e
    }

    pub fn said(&mut self, s: Said) {
        match s {
            Said::Right => (),
            Said::Wrong(why) => {
                self.asking = None;
                self.asks.clear();
                self.note = Some((why, true));
            }
            Said::Text(t) => self.note = Some((t, false)),
            Said::Ask(t) => {
                self.asks = t;
                self.typed.clear();
            }
        }
        self.used = Instant::now();
    }

    fn enter(&mut self) -> Option<Check> {
        // (They still think about the last one, or there is nothing to think about.)
        if (self.asking.is_some() && self.asks.is_empty()) || self.typed.letters() == 0 {
            return None;
        }
        let typed = self.typed.take();
        self.note = Some((t!("one moment").into(), false));
        if let Some(to) = &self.asking {
            self.asks.clear();
            let _ = to.send(typed);
            return None;
        }
        let (to, answers) = mpsc::channel();
        self.asking = Some(to);
        Some((typed, answers))
    }

    pub fn key(&mut self, e: &KeyEvent, held: Modifiers) -> Option<Check> {
        self.used = Instant::now();
        if self.note.as_ref().is_some_and(|n| n.1) {
            self.note = None;
        }
        match e.keysym {
            Keysym::Return | Keysym::KP_Enter => return self.enter(),
            Keysym::Escape => self.typed.clear(),
            Keysym::u | Keysym::U | Keysym::BackSpace if held.ctrl => self.typed.clear(),
            Keysym::BackSpace => self.typed.pop(),
            _ if held.ctrl || held.alt || held.logo => (),
            _ => {
                let text = e.utf8.iter().flat_map(|t| t.chars());
                text.filter(|c| !c.is_control()).for_each(|c| self.typed.push(c));
            }
        }
        None
    }

    /// Somebody is asked.
    pub fn busy(&self) -> bool {
        self.asking.is_some()
    }

    /// There is nothing to see.
    pub fn quiet(&self) -> bool {
        self.typed.letters() == 0 && self.note.is_none()
    }

    /// Returns whether something was forgotten, and when to ask again.
    pub fn forget(&mut self, now: Instant) -> (bool, Option<Instant>) {
        if self.quiet() || self.asking.is_some() {
            return (false, None);
        }
        let until = self.used + FORGET;
        if now < until {
            return (false, Some(until));
        }
        self.typed.clear();
        self.note = None;
        (true, None)
    }

    /// As `look`, for what everybody may read.
    pub fn open_look(&self) -> Look {
        Look { open: Some(self.typed.text().into()), ..self.look() }
    }

    pub fn look(&self) -> Look {
        let (note, bad) = self.note.clone().unwrap_or_default();
        Look { typed: self.typed.letters(), open: None, asks: self.asks.clone(), note, bad }
    }
}

/// How it looks now.
#[derive(Default, Clone)]
pub struct Look {
    /// How many letters.
    pub typed: usize,
    /// It is no secret: this is what was typed.
    pub open: Option<String>,
    pub asks: String,
    pub note: String,
    pub bad: bool,
}

impl Look {
    /// Two lines: what is typed (or `hint`, while that is nothing), and below it what they say.
    pub fn draw(&self, p: &mut Paper, r: Rect, hint: &str, c: &Config, uwc: Rgba) {
        let color = |n| c.colors.get(n, uwc);
        let font = c.font_size;
        let line = Rect { h: r.h / 2.0, ..r };
        if self.typed == 0 {
            let (text, n) = if self.asks.is_empty() { (hint, Color::Dim) } else { (&self.asks[..], Color::Text) };
            p.text(text, line, font, color(n));
        }
        if let Some(text) = &self.open {
            p.text(text, line, font, color(Color::Text));
        }
        let (square, step) = ((font * 0.6).round(), (font * 0.9).round());
        let y = line.y + ((line.h - square) / 2.0).round();
        let squares = if self.open.is_some() { 0 } else { self.typed };
        for i in 0..squares.min((r.w / step) as usize) {
            p.fill(Rect::new(line.x + i as f32 * step, y, square, square), color(Color::Text));
        }
        let below = Rect { y: line.y + line.h, ..line };
        p.text(&self.note, below, font, color(if self.bad { Color::Urgent } else { Color::Text }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(e: &mut Entry, keysym: Keysym) -> Option<Check> {
        let utf8 = keysym.key_char().filter(|c| !c.is_control()).map(String::from);
        e.key(&KeyEvent { time: 0, raw_code: 0, keysym, utf8 }, Modifiers::default())
    }

    #[test]
    fn a_password_and_then_a_code() {
        let mut e = Entry::new();
        assert!(key(&mut e, Keysym::Return).is_none(), "nothing is no password");
        key(&mut e, Keysym::a);
        key(&mut e, Keysym::b);
        assert_eq!(e.look().typed, 2);
        let (typed, answers) = key(&mut e, Keysym::Return).unwrap();
        assert_eq!((typed.letters(), e.look().typed), (2, 0));
        key(&mut e, Keysym::c);
        assert!(key(&mut e, Keysym::Return).is_none() && answers.try_recv().is_err(), "one at a time");
        e.said(Said::Ask("Code".into()));
        assert_eq!((e.look().typed, &e.look().asks[..]), (0, "Code"));
        key(&mut e, Keysym::_1);
        assert!(key(&mut e, Keysym::Return).is_none());
        assert_eq!(answers.try_recv().unwrap().letters(), 1);
        assert_eq!(e.forget(Instant::now() + 2 * FORGET), (false, None), "they are not done");
        e.said(Said::Wrong("no".into()));
        assert!(e.look().bad && e.forget(Instant::now()).1.is_some());
        assert!(e.forget(Instant::now() + 2 * FORGET).0 && e.quiet());
        key(&mut e, Keysym::a);
        assert!(key(&mut e, Keysym::Return).is_some(), "and again");
    }
}

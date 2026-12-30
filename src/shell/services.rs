//! What oblong hears of others and passes on: players, the power profile, the battery. And the calendar, which only the
//! clock knows about.

use jiff::civil::Date;

use super::*;
use crate::battery::Battery;
use crate::media::{Do, Media, Player};
use crate::notes::Note;
use crate::profiles::{Profiles, Service};

#[derive(Default)]
pub struct Playing {
    pub it: Option<Media>,
    /// First the one that orders are for.
    pub(super) players: Vec<Player>,
}

#[derive(Default)]
pub struct Power {
    pub it: Option<Service>,
    pub(super) now: Option<Profiles>,
}

/// The calendar while it is there.
pub(super) struct Month {
    pub output: String,
    pub used: Instant,
    pub near: Option<f32>,
    pub month: Date,
}

/// For the one notification about the battery.
const LOW: u32 = u32::MAX / 2;

impl Shell {
    pub fn plays(&mut self, all: Vec<Player>) {
        self.media.players = all;
        self.dirty(Kind::Controls);
    }

    pub(super) fn play(&mut self, d: Do) -> Result<(), String> {
        if self.media.players.is_empty() {
            return Err(t!("nothing plays").into());
        }
        if let Some(m) = &self.media.it {
            m.ask(d);
        }
        Ok(())
    }

    pub fn profile(&mut self, now: Option<Profiles>) {
        self.profiles.now = now;
        self.dirty(Kind::Controls);
    }

    pub(super) fn next_profile(&mut self, by: isize) {
        if let (Some(p), Some(s)) = (&self.profiles.now, &self.profiles.it) {
            p.next(by).into_iter().for_each(|to| s.set(to));
        }
    }

    pub fn powered(&mut self, now: Battery) {
        let low = |b: &Battery| !b.plugged && b.full <= self.config.bar.items["battery"].low;
        let warn = low(&now) && !self.battery.as_ref().is_some_and(low);
        let over = !low(&now) && self.battery.as_ref().is_some_and(low);
        self.battery = Some(now);
        if warn {
            let summary = t!("The battery is at {}%", now.full);
            let time = bar::time("%H:%M").unwrap_or_default();
            let note = Note { id: LOW, app: t!("Battery").into(), summary, urgent: true, time, ..Default::default() };
            self.said(crate::bus::Said::Note(Box::new(note)));
        } else if over {
            self.said(crate::bus::Said::Close(LOW));
        }
    }

    // ---- the calendar --------------------------------------------------------------------------

    pub(super) fn toggle_calendar(&mut self, output: &str) {
        let was = self.calendar.take();
        self.close_all();
        if was.is_none() {
            let month = jiff::Zoned::now().date();
            self.calendar = Some(Month { output: output.into(), used: Instant::now(), near: self.near, month });
        }
    }

    /// Another month; None: this one.
    pub(super) fn turn_page(&mut self, by: Option<i32>) {
        if let Some(c) = &mut self.calendar {
            c.used = Instant::now();
            c.month = by.map_or_else(|| jiff::Zoned::now().date(), |by| crate::calendar::go(c.month, by));
            self.dirty(Kind::Calendar);
        }
    }

    pub(super) fn calendar_key(&mut self, key: Key) {
        match key {
            Key::Close => self.calendar = None,
            Key::Left | Key::Previous => self.turn_page(Some(-1)),
            Key::Right | Key::Next => self.turn_page(Some(1)),
            Key::Up => self.turn_page(Some(-12)),
            Key::Down => self.turn_page(Some(12)),
            Key::Choose | Key::First => self.turn_page(None),
            _ => (),
        }
    }

    pub(super) fn calendar_panel(&mut self, now: Instant, wake: &mut Wake) -> Option<(String, Place)> {
        let timeout = self.config.calendar.timeout;
        self.calendar.take_if(|c| now >= c.used + timeout || self.state.monitor(&c.output).is_none());
        let c = self.calendar.as_ref()?;
        wake.at(c.used + timeout);
        Some((c.output.clone(), self.beside_bar(crate::calendar::size(&self.config), &c.output, c.near)))
    }

    /// A panel that belongs to what was clicked in the bar there; without that it is in the middle.
    pub(super) fn beside_bar(&self, size: (u32, u32), output: &str, near: Option<f32>) -> Place {
        let mut p =
            Place { size, anchor: Anchor::empty(), margin: 0, x: 0, zone: 0, layer: Layer::Overlay, keyboard: true };
        if let Some((near, m)) = near.zip(self.state.monitor(output)) {
            p.anchor = Anchor::LEFT | if self.config.bar.bottom { Anchor::BOTTOM } else { Anchor::TOP };
            p.x = near.min(m.width - size.0 as f32).max(0.0) as i32;
            p.margin = if self.always() { 0 } else { self.config.bar.height as i32 };
        }
        p
    }
}

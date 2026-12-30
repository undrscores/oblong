//! What goes on for some time and then ends: timers, and staying awake.

use super::*;
use crate::ipc::Awake;
use crate::notes::Note;

/// When something ends: as this program counts time, and as clocks do (ms since 1970).
#[derive(Clone, Copy)]
pub(super) struct End {
    pub until: Instant,
    pub wall: i64,
}

impl End {
    fn after(t: Duration) -> Self {
        let wall = jiff::Timestamp::now().as_millisecond().saturating_add(t.as_millis() as i64);
        Self { until: Instant::now() + t, wall }
    }

    pub fn at(wall: i64) -> Self {
        let left = wall.saturating_sub(jiff::Timestamp::now().as_millisecond());
        Self { until: Instant::now() + Duration::from_millis(left.max(0) as u64), wall }
    }
}

pub(super) struct Timer {
    pub end: End,
    /// How long it was, as it was asked for.
    pub what: String,
    pub text: String,
}

#[derive(Default)]
pub struct Timers {
    /// The next to end first.
    pub(super) all: Vec<Timer>,
    /// The screen stays on: until then, or until it is turned off.
    pub(super) awake: Option<Option<End>>,
    /// Of the notification for the last one.
    note: u32,
}

/// How long is left, in words that change once a minute, or once a second in the last one; and when they change next.
pub(super) fn left(until: Instant, now: Instant) -> (String, Instant) {
    let left = until.saturating_duration_since(now);
    let seconds = left.as_secs_f64().ceil() as u64;
    if seconds <= 60 {
        return (
            format!("{seconds}s"),
            until.checked_sub(Duration::from_secs(seconds.saturating_sub(1))).unwrap_or(now),
        );
    }
    let minutes = seconds.div_ceil(60);
    let text = if minutes < 60 { format!("{minutes}m") } else { format!("{}h {:02}m", minutes / 60, minutes % 60) };
    (text, until.checked_sub(Duration::from_secs((minutes - 1) * 60)).unwrap_or(now))
}

impl Timers {
    /// For a notification of oblong's own: a number that the bus does not come to.
    pub(super) fn number(&mut self) -> u32 {
        self.note = self.note.checked_sub(1).unwrap_or(u32::MAX);
        self.note
    }

    pub(super) fn awake(&self) -> bool {
        self.awake.is_some()
    }

    /// For the bar: the next timer, and how long it stays awake.
    pub(super) fn texts(&self, now: Instant, wake: &mut Wake) -> (String, String) {
        let mut words = |until: Instant| {
            let (text, next) = left(until, now);
            wake.at(next);
            text
        };
        let timer = self.all.first().map(|t| format!("{} {}", t.text, words(t.end.until)).trim().to_string());
        let awake = self.awake.map(|until| match until {
            Some(e) => format!("awake {}", words(e.until)),
            None => "awake".into(),
        });
        (timer.unwrap_or_default(), awake.unwrap_or_default())
    }
}

impl Shell {
    pub(super) fn set_awake(&mut self, to: Option<Awake>) {
        self.timers.awake = match to {
            Some(Awake::For(t)) => Some(Some(End::after(t))),
            Some(Awake::On) => Some(None),
            Some(Awake::Off) => None,
            None => (!self.timers.awake()).then_some(None),
        };
        self.dirty(Kind::Controls);
    }

    /// The answer: what runs.
    pub(super) fn timer(&mut self, start: Option<(Duration, String, String)>) -> String {
        if let Some((after, what, text)) = start {
            self.timers.all.push(Timer { end: End::after(after), what, text });
            self.timers.all.sort_by_key(|t| t.end.until);
        }
        let now = Instant::now();
        self.timers.all.iter().map(|t| format!("{} {}\n", left(t.end.until, now).0, t.text)).collect()
    }

    /// The next one, without its end.
    pub(super) fn stop_timer(&mut self) -> Result<(), String> {
        if self.timers.all.is_empty() {
            return Err("no timer runs".into());
        }
        self.timers.all.remove(0);
        Ok(())
    }

    pub(super) fn turn_timers(&mut self, now: Instant, wake: &mut Wake) {
        if self.timers.awake.take_if(|a| a.is_some_and(|end| end.until <= now)).is_some() {
            self.dirty(Kind::Controls);
        }
        while self.timers.all.first().is_some_and(|t| t.end.until <= now) {
            let t = self.timers.all.remove(0);
            let summary = if t.text.is_empty() { "The time is up".into() } else { t.text };
            let note = Note {
                id: self.timers.number(),
                app: "Timer".into(),
                summary,
                body: t.what,
                urgent: true,
                time: bar::time("%H:%M").unwrap_or_default(),
                ..Default::default()
            };
            self.said(crate::bus::Said::Note(Box::new(note)));
            if self.config.timer.sound {
                crate::sound::beep();
            }
        }
        let ends = self.timers.all.first().map(|t| t.end).into_iter().chain(self.timers.awake.flatten());
        ends.for_each(|e| wake.at(e.until));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_is_left() {
        let now = Instant::now();
        let s = Duration::from_secs;
        for (seconds, text, next) in
            [(600, "10m", 60), (601, "11m", 1), (61, "2m", 1), (60, "60s", 1), (3, "3s", 1), (3700, "1h 02m", 40)]
        {
            let (got, then) = left(now + s(seconds), now);
            assert_eq!((got.as_str(), then - now), (text, s(next)), "{seconds}");
        }
        assert_eq!(left(now, now + s(5)).0, "0s", "it is over");
    }
}

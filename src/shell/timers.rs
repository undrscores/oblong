//! What goes on for some time and then ends: timers, and staying awake; and reminders, which come at a time.

use super::*;
use crate::ipc::Awake;
use crate::notes::Note;
use crate::reminders::{self, Reminder};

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
    /// As they are in the file, the next one first.
    pub(super) reminders: Vec<Reminder>,
}

/// How long is left, in words that change once a minute, or once a second in the last one; and when they change next.
pub(super) fn left(until: Instant, now: Instant) -> (String, Instant) {
    let left = until.saturating_duration_since(now);
    let seconds = left.as_secs_f64().ceil() as u64;
    if seconds <= 60 {
        return (t!("{}s", seconds), until.checked_sub(Duration::from_secs(seconds.saturating_sub(1))).unwrap_or(now));
    }
    let minutes = seconds.div_ceil(60);
    let text =
        if minutes < 60 { t!("{}m", minutes) } else { t!("{}h {}m", minutes / 60, format!("{:02}", minutes % 60)) };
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
            Some(e) => t!("awake {}", words(e.until)),
            None => t!("awake").into(),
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

    /// (In the file they stay when the computer is turned off. It is read again before it changes: there may be more
    /// than one session.)
    fn reminders(&mut self, change: impl FnOnce(&mut Vec<Reminder>)) {
        let Some(file) = apps::dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong/reminders")) else {
            return;
        };
        let was = reminders::read(&file);
        let mut all = was.clone();
        change(&mut all);
        all.sort_by_key(|r| r.at);
        if all != was {
            reminders::write(&file, &all);
        }
        self.timers.reminders = all;
    }

    pub fn read_reminders(&mut self) {
        self.reminders(|_| ());
    }

    /// The answer: which there are.
    pub(super) fn remind(&mut self, new: Option<Reminder>) -> String {
        self.reminders(|all| all.extend(new));
        let now = jiff::Zoned::now();
        self.timers
            .reminders
            .iter()
            .map(|r| format!("{} {}", r.when(&now), r.text).trim_end().to_string() + "\n")
            .collect()
    }

    pub(super) fn forget_reminder(&mut self, which: Option<&Reminder>) -> Result<(), String> {
        let which = which.or(self.timers.reminders.first()).cloned().ok_or("there is no reminder")?;
        self.reminders(|all| all.retain(|r| *r != which));
        Ok(())
    }

    /// Those whose time has come, also while the computer was off.
    fn turn_reminders(&mut self, wake: &mut Wake) {
        // (Not before there is a screen to say it on.)
        if self.state.monitors.is_empty() || self.timers.reminders.is_empty() {
            return;
        }
        let now = jiff::Zoned::now();
        let past = |r: &Reminder| r.at <= now.timestamp().as_millisecond();
        if past(&self.timers.reminders[0]) {
            let mut due = Vec::new();
            self.reminders(|all| due = all.extract_if(.., |r| past(r)).collect());
            for r in due {
                let summary = if r.text.is_empty() { t!("Reminder").to_string() } else { r.text.clone() };
                self.said_by_time(t!("Reminder"), summary, r.when(&now));
            }
        }
        if let Some(r) = self.timers.reminders.first() {
            wake.at(End::at(r.at).until);
        }
    }

    fn said_by_time(&mut self, app: &str, summary: String, body: String) {
        let note = Note {
            id: self.timers.number(),
            app: app.into(),
            summary,
            body,
            urgent: true,
            time: bar::time("%H:%M").unwrap_or_default(),
            ..Default::default()
        };
        self.said(crate::bus::Said::Note(Box::new(note)));
        if self.config.timer.sound {
            crate::sound::beep();
        }
    }

    pub(super) fn turn_timers(&mut self, now: Instant, wake: &mut Wake) {
        self.turn_reminders(wake);
        if self.timers.awake.take_if(|a| a.is_some_and(|end| end.until <= now)).is_some() {
            self.dirty(Kind::Controls);
        }
        while self.timers.all.first().is_some_and(|t| t.end.until <= now) {
            let t = self.timers.all.remove(0);
            let summary = if t.text.is_empty() { t!("The time is up").into() } else { t.text };
            self.said_by_time(t!("Timer"), summary, t.what);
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

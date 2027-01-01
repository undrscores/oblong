//! Reminders: what is to be said at a time, today or on another day. They are in a file, so they stay when the computer
//! was off; one whose time came in the meantime is said at the next login.

use std::path::Path;

use jiff::{civil, ToSpan, Zoned};

#[derive(Clone, PartialEq, Debug)]
pub struct Reminder {
    /// In ms since 1970.
    pub at: i64,
    pub text: String,
}

/// `[DAY] TIME [TEXT]`, or `TIME [DAY] [TEXT]`: "15:00 call mom", "tomorrow 9:00 bins", "20m tea". None: it is not that.
pub fn parse(words: &str, now: &Zoned) -> Option<Reminder> {
    let (first, rest) = split(words);
    if let Some(after) = crate::config::time(first) {
        let at = now.timestamp().as_millisecond() + after.as_millis() as i64;
        return Some(Reminder { at, text: rest.into() });
    }
    let (second, last) = split(rest);
    let (day, time, text) = match (day(first, now), clock(first)) {
        (Some(d), _) => (Some(d), clock(second)?, last),
        (_, Some(t)) => match day(second, now) {
            Some(d) => (Some(d), t, last),
            None => (None, t, rest),
        },
        _ => return None,
    };
    let on = |d: civil::Date| d.to_datetime(time).to_zoned(now.time_zone().clone()).ok();
    let then = match day {
        // (A weekday can be today, when its time is still to come.)
        Some((d, week)) => on(d).filter(|t| t > now).or_else(|| on(d.checked_add(7.days()).ok()?).filter(|_| week))?,
        None => on(now.date()).filter(|t| t > now).or_else(|| on(now.date().tomorrow().ok()?))?,
    };
    Some(Reminder { at: then.timestamp().as_millisecond(), text: text.into() })
}

fn split(s: &str) -> (&str, &str) {
    let (a, b) = s.trim().split_once(char::is_whitespace).unwrap_or((s.trim(), ""));
    (a, b.trim())
}

fn clock(s: &str) -> Option<civil::Time> {
    let (h, m) = s.split_once(':')?;
    let digits = |s: &str| (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    (digits(h) && m.len() == 2 && digits(m)).then_some(())?;
    civil::Time::new(h.parse().ok()?, m.parse().ok()?, 0, 0).ok()
}

/// The day, and whether it is a day of the week, of which there is always another one.
fn day(s: &str, now: &Zoned) -> Option<(civil::Date, bool)> {
    let s = s.to_lowercase();
    let is = |en: &str, own: &str| s == en || s == own.to_lowercase();
    if is("today", t!("today")) {
        return Some((now.date(), false));
    }
    if is("tomorrow", t!("tomorrow")) {
        return Some((now.date().tomorrow().ok()?, false));
    }
    if let Ok(d) = s.parse::<civil::Date>() {
        return (s.len() == 10).then_some((d, false));
    }
    (0..7).filter_map(|n| now.date().checked_add(n.days()).ok()).find_map(|d| {
        let named = [
            d.strftime("%A").to_string(),
            d.strftime("%a").to_string(),
            crate::words::date("%A", d),
            crate::words::date("%a", d),
        ];
        named.iter().any(|n| n.to_lowercase().trim_end_matches('.') == s).then_some((d, true))
    })
}

impl Reminder {
    /// When it is: "15:00", "tomorrow 9:00", "Tue 5 Jan 9:00".
    pub fn when(&self, now: &Zoned) -> String {
        let Ok(at) = jiff::Timestamp::from_millisecond(self.at) else { return String::new() };
        let at = at.to_zoned(now.time_zone().clone());
        let clock = at.strftime("%H:%M").to_string();
        if at.date() == now.date() {
            clock
        } else if now.date().tomorrow().is_ok_and(|t| t == at.date()) {
            format!("{} {clock}", t!("tomorrow"))
        } else {
            format!("{} {clock}", crate::words::date("%a %-d %b", at.date()))
        }
    }
}

/// A line for each: when, and what.
pub fn read(file: &Path) -> Vec<Reminder> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let one = |l: &str| {
        let (at, text) = l.split_once(' ')?;
        Some(Reminder { at: at.parse().ok()?, text: text.into() })
    };
    let mut all: Vec<_> = text.lines().filter_map(one).collect();
    all.sort_by_key(|r| r.at);
    all
}

pub fn write(file: &Path, all: &[Reminder]) {
    let line = |r: &Reminder| format!("{} {}\n", r.at, r.text.replace(|c: char| c.is_control(), " "));
    crate::apps::write(file, &all.iter().map(line).collect::<String>());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (Not by its name: where Nix builds there is no list of time zones.)
    fn utc(at: &str) -> Zoned {
        at.parse::<civil::DateTime>().unwrap().to_zoned(jiff::tz::TimeZone::UTC).unwrap()
    }

    /// A Thursday.
    fn now() -> Zoned {
        utc("2026-12-31T14:30:00")
    }

    #[test]
    fn times_and_days() {
        for (typed, when, text) in [
            ("15:00 call mom", "2026-12-31T15:00:00", "call mom"),
            ("9:00 bins", "2027-01-01T09:00:00", "bins"),
            ("tomorrow 9:00 bins", "2027-01-01T09:00:00", "bins"),
            ("9:00 tomorrow bins", "2027-01-01T09:00:00", "bins"),
            ("fri 8:15", "2027-01-01T08:15:00", ""),
            ("Thursday 15:00 now", "2026-12-31T15:00:00", "now"),
            ("thu 9:00 next", "2027-01-07T09:00:00", "next"),
            ("2027-02-28 12:00 tax return", "2027-02-28T12:00:00", "tax return"),
            ("20m tea", "2026-12-31T14:50:00", "tea"),
        ] {
            let r = parse(typed, &now()).unwrap_or_else(|| panic!("{typed}"));
            let at = jiff::Timestamp::from_millisecond(r.at).unwrap().to_zoned(jiff::tz::TimeZone::UTC);
            assert_eq!((at, r.text.as_str()), (utc(when), text), "{typed}");
        }
        for typed in [
            "",
            "call mom",
            "tomorrow",
            "tomorrow call",
            "25:00 x",
            "today 9:00 over",
            "2026-01-01 9:00 over",
            "15:0 x",
        ] {
            assert_eq!(parse(typed, &now()), None, "{typed}");
        }
    }

    #[test]
    fn said_when() {
        let when = |typed: &str| parse(typed, &now()).unwrap().when(&now());
        assert_eq!((when("15:00").as_str(), when("9:00").as_str()), ("15:00", "tomorrow 09:00"));
        assert_eq!(when("2027-01-05 9:00"), "Tue 5 Jan 09:00");
    }

    #[test]
    fn kept_in_a_file() {
        let dir = std::env::temp_dir().join(format!("oblong-reminders-{}", std::process::id()));
        let file = dir.join("state/reminders");
        assert_eq!(read(&file), []);
        let one = |at, text: &str| Reminder { at, text: text.into() };
        write(&file, &[one(5, "later on"), one(3, "")]);
        assert_eq!(read(&file), [one(3, ""), one(5, "later on")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! What goes on when oblong is started again, after an update or a crash: timers, staying awake, do not disturb, the bar
//! that was put away, notifications that were missed, a film that is being made. It is in a file in the runtime
//! directory, which is gone when you log out.

use super::*;
use crate::notes::Note;
use crate::shell::timers::{End, Timer};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

/// Moments are in ms since 1970.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default, Debug)]
#[serde(default)]
pub struct Stays {
    /// When it ends, how long it was, its text.
    timers: Vec<(i64, String, String)>,
    /// Until then; 0: until it is turned off.
    awake: Option<i64>,
    quiet: bool,
    /// Game mode by hand.
    game: Option<bool>,
    bar: Option<bool>,
    notes: Vec<Missed>,
    /// Tags with a set of their own: the set, and which picture of it shows.
    wallpapers: std::collections::BTreeMap<u32, (String, Option<PathBuf>)>,
    pub film: Option<Film>,
}

/// (Without its buttons: the program does not know the new oblong.)
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Missed {
    app: String,
    desktop: String,
    summary: String,
    body: String,
    urgent: bool,
    time: String,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Film {
    pub pid: u32,
    /// When that process began, as the kernel counts it: another one may have its number later.
    pub began: u64,
    pub since: i64,
    pub file: PathBuf,
    /// Where the program writes what it has to say.
    pub said: PathBuf,
}

fn path() -> Option<PathBuf> {
    crate::ipc::path().ok().map(|p| p.with_extension("json"))
}

fn write(path: &std::path::Path, what: &Stays) -> std::io::Result<()> {
    let new = path.with_extension("new");
    // (Notifications are nobody else's business.)
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    f.write_all(&serde_json::to_vec(what)?)?;
    std::fs::rename(new, path)
}

impl Shell {
    /// At the end of a turn: write down what is new.
    pub(super) fn write_down(&mut self) {
        let missed = |n: &Note| Missed {
            app: n.app.clone(),
            desktop: n.desktop.clone(),
            summary: n.summary.clone(),
            body: n.body.clone(),
            urgent: n.urgent,
            time: n.time.clone(),
        };
        let now = Stays {
            timers: self.timers.all.iter().map(|t| (t.end.wall, t.what.clone(), t.text.clone())).collect(),
            awake: self.timers.awake.map(|end| end.map_or(0, |e| e.wall)),
            quiet: self.notices.notes.quiet,
            game: self.game.by_hand,
            bar: self.kept,
            // (Also those that show: they were not all read yet.)
            notes: self.notices.notes.all.iter().filter(|n| !n.transient).map(missed).collect(),
            wallpapers: self.wallpapers.of_tags.clone(),
            film: self.record.film(),
        };
        if now != self.stays {
            if let Some(e) = path().and_then(|p| write(&p, &now).err()) {
                eprintln!("oblong: what is to stay when it starts again: {e}");
            }
            self.stays = now;
        }
    }

    /// At the start: what the one before this left.
    pub fn go_on(&mut self) {
        let Some(text) = path().and_then(|p| std::fs::read(p).ok()) else { return };
        // (Of another version, maybe: then without.)
        let Ok(s) = serde_json::from_slice::<Stays>(&text) else { return };
        for (wall, what, text) in &s.timers {
            self.timers.all.push(Timer { end: End::at(*wall), what: what.clone(), text: text.clone() });
        }
        self.timers.awake = s.awake.map(|wall| (wall != 0).then(|| End::at(wall)));
        self.notices.notes.quiet = s.quiet;
        self.game.by_hand = s.game;
        self.kept = s.bar;
        self.wallpapers.of_tags.clone_from(&s.wallpapers);
        for n in s.notes.iter().cloned() {
            let (id, Missed { app, desktop, summary, body, urgent, time }) = (self.timers.number(), n);
            self.notices.notes.all.push(Note { id, app, desktop, summary, body, urgent, time, ..Note::default() });
        }
        if let Some(f) = &s.film {
            self.record.go_on(f);
        }
        self.stays = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_another_version_is_read_as_far_as_it_goes() {
        let read = |t: &str| serde_json::from_str::<Stays>(t).unwrap();
        assert_eq!(read("{}"), Stays::default());
        assert_eq!(read(r#"{"quiet": true, "new": 1}"#), Stays { quiet: true, ..Stays::default() });
        let all = Stays {
            timers: vec![(1, "10m".into(), "tea".into())],
            awake: Some(0),
            bar: Some(false),
            film: Some(Film { pid: 1, began: 2, since: 3, file: "/x".into(), said: "/y".into() }),
            ..Stays::default()
        };
        assert_eq!(read(&serde_json::to_string(&all).unwrap()), all);
    }
}

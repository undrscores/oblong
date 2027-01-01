//! Bringing back a preset: windows that are open go to their places, and the others when their programs have opened them.

use std::collections::HashSet;

use super::*;
use crate::presets::{self, Do, Placed, Preset};

/// So long a program has to open its window.
const PATIENCE: Duration = Duration::from_secs(60);
/// A window that comes takes the screen to it, and it goes back to where it was. Later than this somebody has gone
/// elsewhere.
const LOOK: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Bringing {
    /// Those that have no window yet.
    waits: Vec<Placed>,
    /// Windows that are not for them: they were there before, or have their place.
    not: HashSet<u32>,
    until: Option<Instant>,
    /// What the screen is to show in the end.
    look: Vec<String>,
}

impl Shell {
    pub(super) fn preset(&mut self, what: Do) -> Result<String, String> {
        let mut all = presets::read();
        let unknown = |name: &str| t!("there is no preset \"{}\"", name);
        match what {
            Do::List => return Ok(all.iter().map(|(name, w)| format!("{name} ({})\n", w.windows.len())).collect()),
            Do::Save(name) => {
                let apps = apps::all();
                let now = presets::now(&self.state, |id| apps::of_window(&apps, id).map(|a| a.id.clone()));
                if now.is_empty() {
                    return Err(t!("no window is open").into());
                }
                let n = now.windows.len();
                self.tell(t!("\"{}\" is saved, with {} windows. Type its name in the launcher", name, n), None);
                all.insert(name, now);
                presets::write(&all);
            }
            Do::Forget(name) => {
                all.remove(&name).ok_or_else(|| unknown(&name))?;
                presets::write(&all);
            }
            Do::Bring(name) => self.bring(all.remove(&name).ok_or_else(|| unknown(&name))?),
        }
        Ok(String::new())
    }

    fn bring(&mut self, preset: Preset) {
        let protocol = self.state.protocol;
        preset.places(protocol).iter().for_each(|c| self.uwc.send(c));
        let (look, all) = (preset.look(protocol), preset.windows);
        let there = presets::assign(&all, &self.state.windows);
        self.bringing = Bringing {
            waits: Vec::new(),
            not: self.state.windows.iter().map(|w| w.id).collect(),
            until: Some(Instant::now() + PATIENCE),
            look: look.clone(),
        };
        let apps = apps::all();
        for (p, id) in all.into_iter().zip(there) {
            if let Some(w) = self.state.windows.iter().find(|w| Some(w.id) == id) {
                let commands = p.commands(w, &self.state);
                commands.iter().for_each(|c| self.uwc.send(c));
                continue;
            }
            let app = p.app.as_ref().and_then(|id| apps.iter().find(|a| a.id == *id));
            if let Some(app) = app.or_else(|| apps::of_window(&apps, &p.app_id)).cloned() {
                self.launch(&app);
            } else if apps::in_path(&p.app_id) {
                self.spawn(std::slice::from_ref(&p.app_id), None);
            } else {
                self.say(t!("nothing is known that starts {}", p.app_id));
                continue;
            }
            self.bringing.waits.push(p);
        }
        look.iter().for_each(|c| self.uwc.send(c));
    }

    pub(super) fn turn_presets(&mut self, now: Instant, wake: &mut Wake) {
        let Some(until) = self.bringing.until.filter(|_| !self.bringing.waits.is_empty()) else { return };
        for w in &self.state.windows {
            // (One with the same title first: two of a program can open in any order.)
            let waits = &self.bringing.waits;
            let same = |p: &Placed| p.app_id == w.app_id;
            let i = waits.iter().position(|p| same(p) && p.title == w.title).or_else(|| waits.iter().position(same));
            let Some(i) = i.filter(|_| !self.bringing.not.contains(&w.id)) else { continue };
            self.bringing.not.insert(w.id);
            let p = self.bringing.waits.remove(i);
            p.commands(w, &self.state).iter().for_each(|c| self.uwc.send(c));
            if until.saturating_duration_since(now) > PATIENCE - LOOK {
                self.bringing.look.iter().for_each(|c| self.uwc.send(c));
            }
        }
        if now >= until {
            let late: Vec<_> = self.bringing.waits.drain(..).map(|p| p.app_id).collect();
            if !late.is_empty() {
                self.say(t!("no window came of {}", late.join(", ")));
            }
        } else if !self.bringing.waits.is_empty() {
            wake.at(until);
        }
    }
}

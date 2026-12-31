//! Volume, brightness, HDR and the night light: what keys, sliders and commands do to them.

use super::*;
use crate::controls::{self, Level, Row, Value, What};
use crate::ipc::Change;
use crate::light::{Ask, Found};
use crate::sound::Side;

/// The panel with everything, while it is there.
pub(super) struct Controls {
    pub output: String,
    pub used: Instant,
    /// The row that the keys are for: where it was, and what is in it. (Others come and go: a program that plays.)
    at: usize,
    on: Option<What>,
    /// The slider that the pointer holds.
    drag: Option<What>,
}

impl Controls {
    pub(super) fn at(&self, rows: &[Row]) -> usize {
        let there = self.on.as_ref().and_then(|w| rows.iter().position(|r| r.what == *w));
        there.unwrap_or(self.at).min(rows.len().saturating_sub(1))
    }

    fn choose(&mut self, at: usize, rows: &[Row]) {
        (self.at, self.on) = (at, rows.get(at).map(|r| r.what.clone()));
    }
}

/// uwc takes nothing darker.
const DARKEST: f32 = 40.0;

fn side(l: Level) -> Option<Side> {
    match l {
        Level::Volume => Some(Side::Output),
        Level::Microphone => Some(Side::Input),
        Level::Brightness => None,
    }
}

fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

impl Shell {
    // ---- the sound server ----------------------------------------------------------------------

    /// Connect to it, now or when it is there.
    pub(super) fn listen(&mut self, now: Instant, wake: &mut Wake) {
        if self.sound.is_some() {
            return;
        }
        if now < self.sound_next {
            return wake.at(self.sound_next);
        }
        self.sound_wait = (self.sound_wait * 2).clamp(Duration::from_secs(1), Duration::from_secs(60));
        self.sound_next = now + self.sound_wait;
        wake.at(self.sound_next);
        let Ok(sound) = Sound::connect() else { return };
        let Ok(socket) = sound.socket.try_clone() else { return };
        let source = Generic::new(socket, Interest::READ, Mode::Level);
        let read = |_: Readiness, _: &mut NoIoDrop<UnixStream>, s: &mut Self| match s.sound.as_mut().map(Sound::read) {
            Some(Ok(news)) => {
                s.sound_wait = Duration::ZERO;
                if news {
                    s.dirty(Kind::Controls);
                    s.dirty(Kind::Level);
                }
                Ok(PostAction::Continue)
            }
            _ => {
                s.sound = None;
                s.dirty(Kind::Controls);
                Ok(PostAction::Remove)
            }
        };
        if self.handle.insert_source(source, read).is_ok() {
            self.sound = Some(sound);
        }
    }

    /// The volume, and whether there is any sound.
    pub(super) fn volume(&self, side: Side) -> Option<(f32, bool)> {
        let s = self.sound.as_ref()?;
        let d = if side == Side::Output { &s.output } else { &s.input };
        d.used().map(|d| (d.volume(), d.muted))
    }

    // ---- monitors ------------------------------------------------------------------------------

    /// Ask the monitors how bright they are.
    pub(super) fn look(&self) {
        let _ = self.ask_light.send(Ask::Look(self.state.monitors.iter().map(|m| m.name.clone()).collect()));
    }

    pub fn found(&mut self, (name, light): Found) {
        // (It failed just now, when somebody wanted something of it.)
        if let (Some(Ok(_)), Err(e)) = (self.lights.get(&name), &light) {
            self.say(t!("the brightness of {}: {}", name, e));
        }
        self.lights.insert(name, light);
        self.dirty(Kind::Controls);
    }

    /// uwc says what is now. A monitor that is in HDR mode for the first time gets the brightness it had last time.
    pub(super) fn whites_again(&mut self) {
        let hdr = self.state.monitors.iter().filter_map(|m| Some((&m.name, m.hdr?.white)));
        for (name, wanted) in hdr.filter_map(|(n, white)| Some((n, self.whites.is(n, white)?))) {
            self.uwc.send(&format!("hdr-white {name} {wanted}"));
        }
    }

    /// In HDR mode, what is white says how bright the desktop is: uwc makes it so. Otherwise the monitor itself.
    fn brightness(&self, output: &str) -> Result<f32, String> {
        match self.state.monitor(output).and_then(|m| m.hdr) {
            Some(h) => Ok(h.white / self.config.controls.hdr_brightest),
            None => self.lights.get(output).cloned().unwrap_or(Err(t!("the monitor has not answered yet").into())),
        }
    }

    fn set_brightness(&mut self, output: &str, to: f32) {
        let most = self.config.controls.hdr_brightest;
        let m = self.state.monitors.iter_mut().find(|m| m.name == output);
        if let Some(hdr) = m.and_then(|m| m.hdr.as_mut()) {
            hdr.white = (to * most).round().max(DARKEST);
            self.uwc.send(&format!("hdr-white {output} {}", hdr.white));
            self.whites.set(output, hdr.white);
            self.whites_due = Some(Instant::now() + Duration::from_secs(2));
        } else if let Some(Ok(level)) = self.lights.get_mut(output) {
            *level = to;
            let _ = self.ask_light.send(Ask::Set(output.into(), to));
        }
    }

    // ---- what is asked -------------------------------------------------------------------------

    fn value(&self, l: Level, output: &str) -> Result<f32, String> {
        match side(l) {
            Some(s) => self.volume(s).map(|v| v.0).ok_or(match (s, &self.sound) {
                (_, None) => t!("there is no sound server (PipeWire with pipewire-pulse)").into(),
                (Side::Output, _) => t!("there are no speakers").into(),
                (Side::Input, _) => t!("there is no microphone").into(),
            }),
            None => self.brightness(output),
        }
    }

    fn set_value(&mut self, l: Level, output: &str, to: f32) {
        match (side(l), &mut self.sound) {
            (Some(side), Some(s)) => s.set_volume(side, to.clamp(0.0, self.config.controls.loudest)),
            (None, _) => self.set_brightness(output, to.clamp(0.0, 1.0)),
            _ => (),
        }
        self.dirty(Kind::Controls);
        self.dirty(Kind::Level);
    }

    /// What the slider of a row is at, and the most that it goes to.
    fn slider(&self, w: &What, output: &str) -> Option<(f32, f32)> {
        match w {
            What::Level(l) => {
                let most = if side(*l).is_some() { self.config.controls.loudest } else { 1.0 };
                Some((self.value(*l, output).ok()?, most))
            }
            What::Program(name) => {
                let p = self.sound.as_ref()?.programs.iter().find(|p| p.name == *name)?;
                Some((p.volume(), 1.0))
            }
            _ => None,
        }
    }

    fn slide(&mut self, w: &What, output: &str, to: f32) {
        match (w, &mut self.sound) {
            (What::Level(l), _) => self.set_value(*l, output, to),
            (What::Program(name), Some(s)) => {
                s.set_program(name, to.clamp(0.0, 1.0));
                self.dirty(Kind::Controls);
            }
            _ => (),
        }
    }

    /// A step of a key or of the wheel.
    fn nudge(&mut self, w: &What, output: &str, by: f32) {
        match (w, self.slider(w, output)) {
            (What::Level(l), _) => drop(self.change_level(*l, Change::By(by))),
            (What::Program(name), Some((was, most))) => {
                self.slide(w, output, (was + by).min(most.max(was)));
                if let Some(s) = self.sound.as_mut().filter(|_| by > 0.0) {
                    s.mute_program(name, false);
                }
            }
            _ => (),
        }
    }

    /// A key or a command: do it, and show it for a moment.
    pub(super) fn change_level(&mut self, l: Level, change: Change) -> Result<(), String> {
        let output = self.controls.as_ref().map_or(&self.state.selmon, |c| &c.output).clone();
        let was = self.value(l, &output)?;
        match (change, side(l)) {
            (Change::By(by), _) => {
                let most = if side(l).is_some() { self.config.controls.loudest } else { 1.0 };
                // (Somebody else may have made it louder than it gets here: louder is not softer.)
                self.set_value(l, &output, (was + by).min(most.max(was)));
                // Louder means that you want to hear it.
                if let (Some(s), Some(side), true) = (&mut self.sound, side(l), by > 0.0) {
                    s.mute(side, false);
                }
            }
            (Change::To(to), _) => self.set_value(l, &output, to),
            (Change::Mute(on), Some(side)) => {
                let muted = self.volume(side).is_some_and(|v| v.1);
                if let Some(s) = &mut self.sound {
                    s.mute(side, on.unwrap_or(!muted));
                }
            }
            (Change::Mute(_), None) => return Err("brightness cannot be muted".into()),
        }
        self.level = Some((output, l, Instant::now() + self.config.level.linger));
        self.dirty(Kind::Controls);
        self.dirty(Kind::Level);
        Ok(())
    }

    pub(super) fn set_hdr(&mut self, output: &str, on: Option<bool>) -> Result<(), String> {
        let m = self.state.monitor(output).ok_or("there is no monitor")?;
        if !m.hdr_capable && m.hdr.is_none() {
            return Err(format!("{output} cannot do HDR, or does not say so (`hdr-peak` in uwc's config)"));
        }
        let word = if on.unwrap_or(m.hdr.is_none()) { "on" } else { "off" };
        self.uwc.send(&format!("hdr {output} {word}"));
        Ok(())
    }

    pub(super) fn set_night(&mut self, on: Option<bool>) -> Result<(), String> {
        if self.night.manager.is_none() {
            return Err(t!("this uwc has no night light").into());
        }
        let on = on.unwrap_or(!self.night.on(&self.config.night));
        self.night.set(&self.config.night, on);
        self.dirty(Kind::Controls);
        Ok(())
    }

    pub(super) fn turn_night(&mut self, qh: &QueueHandle<Self>, wake: &mut Wake) {
        let name = |o: &WlOutput| self.outputs.info(o).and_then(|i| i.name);
        let all: Vec<_> = self.outputs.outputs().filter_map(|o| Some((name(&o)?, o))).collect();
        if let Some(t) = self.night.turn(&self.config.night, &all, qh) {
            wake.at(Instant::now() + t);
        }
    }

    // ---- the panel -----------------------------------------------------------------------------

    pub(super) fn toggle_controls(&mut self, output: &str) {
        let was = self.controls.take();
        self.close_all();
        self.level = None;
        if was.is_none() {
            // It may have been changed with the buttons on the monitor.
            self.look();
            self.controls = Some(Controls { output: output.into(), used: Instant::now(), at: 0, on: None, drag: None });
        }
    }

    fn row(&self, l: Level, output: &str) -> Option<Row> {
        let at = self.value(l, output).ok()?;
        let hdr = self.state.monitor(output).and_then(|m| m.hdr).filter(|_| l == Level::Brightness);
        let quiet = side(l).and_then(|s| self.volume(s)).is_some_and(|v| v.1);
        let text = match hdr {
            _ if quiet => t!("off").into(),
            Some(h) => t!("{} nits", h.white.round()),
            None => percent(at),
        };
        let most = if side(l).is_some() { self.config.controls.loudest } else { 1.0 };
        let label = match l {
            Level::Volume => t!("Volume"),
            Level::Microphone => t!("Microphone"),
            Level::Brightness => t!("Brightness"),
        };
        let label = label.to_string();
        Some(Row { what: What::Level(l), label, value: Value::Slider { at: at / most, text, quiet } })
    }

    /// The one that shows for a moment.
    pub(super) fn level_row(&self) -> Option<Row> {
        let (output, l, _) = self.level.as_ref()?;
        self.row(*l, output)
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        let Some(c) = &self.controls else { return Vec::new() };
        let mut all = Vec::new();
        for (l, what) in [(Level::Volume, What::Output as fn(String) -> What), (Level::Microphone, What::Input)] {
            all.extend(self.row(l, &c.output));
            let Some(s) = &self.sound else { continue };
            let d = if l == Level::Volume { &s.output } else { &s.input };
            // One needs no choice, unless none is in use.
            if d.all.len() > 1 || d.used().is_none() {
                let used = d.used().map(|d| &d.name);
                all.extend(d.all.iter().map(|d| Row {
                    what: what(d.name.clone()),
                    label: d.label.clone(),
                    value: Value::Choice(used == Some(&d.name)),
                }));
            }
            if l == Level::Volume {
                all.extend(s.programs.iter().map(|p| Row {
                    what: What::Program(p.name.clone()),
                    label: p.name.clone(),
                    value: Value::Slider {
                        at: p.volume(),
                        text: if p.muted { t!("off").into() } else { percent(p.volume()) },
                        quiet: p.muted,
                    },
                }));
            }
        }
        let more = |what, label: &str, text| Row { what, label: label.into(), value: Value::More(text) };
        if let Some(p) = self.media.players.first() {
            all.push(more(What::Media, if p.playing { t!("Playing") } else { t!("Paused") }, p.about()));
        }
        all.extend(self.row(Level::Brightness, &c.output));
        let switch = |what, label: &str, on| Row { what, label: label.into(), value: Value::Switch(on) };
        if let Some(m) = self.state.monitor(&c.output).filter(|m| m.hdr_capable || m.hdr.is_some()) {
            all.push(switch(What::Hdr, "HDR", m.hdr.is_some()));
        }
        if self.night.manager.is_some() {
            all.push(switch(What::Night, t!("Night light"), self.night_on));
        }
        all.push(switch(What::Awake, t!("Stay awake"), self.timers.awake()));
        all.push(switch(What::Quiet, t!("Do not disturb"), self.notices.notes.is_quiet()));
        all.push(switch(What::Game, t!("Game mode"), self.game.on));
        if let Some(p) = &self.profiles.now {
            all.push(more(What::Profile, t!("Power profile"), crate::words::known(&p.now.replace('-', " ")).into()));
        }
        if let Some(n) = &self.lists.net {
            let text = Some(n.short()).filter(|t| !t.is_empty()).unwrap_or(t!("connected").into());
            all.push(more(What::Network, t!("Network"), text));
        }
        if let Some(b) = &self.lists.blue {
            let on = b.devices.iter().filter(|d| d.is == crate::network::Is::On).map(|d| &d.name[..]);
            let names = on.collect::<Vec<_>>().join(", ");
            let text = if !b.on {
                t!("off").into()
            } else if names.is_empty() {
                t!("nothing connected").into()
            } else {
                names
            };
            all.push(more(What::Bluetooth, t!("Bluetooth"), text));
        }
        all
    }

    /// Enter, or a click: do what this row is for.
    fn press(&mut self, r: &Row) {
        let output = self.controls.as_ref().map(|c| c.output.clone()).unwrap_or_default();
        let done = match &r.what {
            What::Level(l) => side(*l).map_or(Ok(()), |_| self.change_level(*l, Change::Mute(None))),
            What::Output(name) | What::Input(name) => {
                let side = if matches!(r.what, What::Output(_)) { Side::Output } else { Side::Input };
                if let Some(s) = &mut self.sound {
                    s.choose(side, name);
                }
                Ok(())
            }
            What::Program(name) => {
                let muted = |s: &Sound| s.programs.iter().any(|p| p.name == *name && p.muted);
                if let Some(s) = &mut self.sound {
                    s.mute_program(name, !muted(s));
                }
                Ok(())
            }
            What::Media => self.play(crate::media::Do::Toggle),
            What::Hdr => self.set_hdr(&output, None),
            What::Night => self.set_night(None),
            What::Awake => {
                self.set_awake(None);
                Ok(())
            }
            What::Quiet => {
                self.set_quiet(None);
                Ok(())
            }
            What::Game => {
                self.set_game(None);
                Ok(())
            }
            What::Profile => {
                self.next_profile(1);
                Ok(())
            }
            What::Network => self.toggle_network(&output),
            What::Bluetooth => self.toggle_bluetooth(&output),
        };
        if let Err(e) = done {
            self.say(e);
        }
        self.dirty(Kind::Controls);
    }

    pub(super) fn controls_key(&mut self, key: Key) {
        let rows = self.rows();
        let Some(c) = &mut self.controls else { return };
        c.used = Instant::now();
        let at = c.at(&rows);
        c.choose(at, &rows);
        let row = rows.get(at).cloned();
        let output = c.output.clone();
        let forward = key == Key::Right;
        let by = self.config.controls.step * if forward { 1.0 } else { -1.0 };
        match (key, row) {
            (Key::Close, _) => self.controls = None,
            (Key::Left | Key::Right, Some(Row { what, value: Value::Slider { .. }, .. })) => {
                self.nudge(&what, &output, by);
            }
            (Key::Left | Key::Right, Some(Row { what: What::Media, .. })) => {
                drop(self.play(if forward { crate::media::Do::Next } else { crate::media::Do::Previous }));
            }
            (Key::Left | Key::Right, Some(Row { what: What::Profile, .. })) => {
                self.next_profile(if forward { 1 } else { -1 });
            }
            (Key::Choose, Some(r)) => self.press(&r),
            // (Into what is behind it.)
            (Key::Right, Some(r)) if matches!(r.value, Value::More(_)) => self.press(&r),
            (k, _) => c.choose(step(at, rows.len(), k).unwrap_or(at), &rows),
        }
        self.dirty(Kind::Controls);
    }

    pub(super) fn controls_button(&mut self, p: (f32, f32), left: bool, down: bool) {
        let rows = self.rows();
        let Some(c) = &mut self.controls else { return };
        c.used = Instant::now();
        c.drag = None;
        let Some(i) = controls::row_at(p.1, rows.len(), &self.config).filter(|_| down) else { return };
        c.choose(i, &rows);
        let slides = matches!(rows[i].value, Value::Slider { .. });
        if slides && left {
            c.drag = Some(rows[i].what.clone());
            self.controls_moved(p);
        } else if slides || left {
            self.press(&rows[i]);
        }
    }

    /// The pointer, with a slider or without one.
    pub(super) fn controls_moved(&mut self, p: (f32, f32)) {
        let rows = self.rows();
        let Some(c) = &mut self.controls else { return };
        c.used = Instant::now();
        let Some(what) = c.drag.clone() else {
            if let Some(i) = controls::row_at(p.1, rows.len(), &self.config) {
                c.choose(i, &rows);
            }
            return self.dirty(Kind::Controls);
        };
        let output = c.output.clone();
        let Some((was, most)) = self.slider(&what, &output) else { return };
        // (Whole percents.)
        let to = (controls::value_at(p.0, &self.config) * most * 100.0).round() / 100.0;
        if (was - to).abs() > 0.001 {
            self.slide(&what, &output, to);
        }
    }

    pub(super) fn controls_scroll(&mut self, p: (f32, f32), steps: i32) {
        let rows = self.rows();
        let Some(i) = controls::row_at(p.1, rows.len(), &self.config) else { return };
        let Some(c) = &mut self.controls else { return };
        c.used = Instant::now();
        let output = c.output.clone();
        // Down is less.
        self.nudge(&rows[i].what, &output, -steps as f32 * self.config.controls.step);
    }

    /// For `oblong state`.
    pub(super) fn levels_json(&self) -> serde_json::Value {
        let sound = |side| {
            self.volume(side).map(|(v, muted)| serde_json::json!({ "volume": (v * 100.0).round(), "muted": muted }))
        };
        let lights: HashMap<_, _> =
            self.lights.iter().map(|(n, l)| (n, l.as_ref().map(|v| (v * 100.0).round()).ok())).collect();
        serde_json::json!({ "output": sound(Side::Output), "input": sound(Side::Input), "brightness": lights,
            "night": self.night_on })
    }

    pub(super) fn row_json(r: &Row) -> serde_json::Value {
        match &r.value {
            Value::Slider { at, text, quiet } => {
                serde_json::json!({ "label": r.label, "at": at, "text": text, "quiet": quiet })
            }
            Value::More(text) => serde_json::json!({ "label": r.label, "text": text }),
            Value::Switch(on) | Value::Choice(on) => serde_json::json!({ "label": r.label, "on": on }),
        }
    }
}

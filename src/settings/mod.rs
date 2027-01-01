//! `oblong settings`: a window with everything that can be set, in oblong and in uwc. It is a program of its own that
//! only reads and writes the two config files, one setting at a time (edit.rs); oblong and uwc notice that themselves.
//! What is in the window and what keys do is here, how it looks in look.rs, its Wayland part in window.rs.

mod binds;
mod field;
mod look;
mod model;
mod window;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};

use crate::config::{self, rgba, Config, Rgba};
use crate::edit::{self, Way};
use crate::files::{self, Files};
use crate::keys::{key, step, Key};
use crate::uwc::{News, State, Uwc};
use crate::words;
pub use binds::Binds;
use binds::{Bind, With};
use field::Field;
pub use model::Described;
use model::{App, Item, Kind, PAGES};
pub use window::run;

/// What pages and groups are called, for words.rs.
#[cfg(test)]
pub use model::headings;

/// A key that is held changes a value many times: it is written when that ends.
const REST: Duration = Duration::from_millis(200);
/// How long to look whether the picture is still right.
const KEEP: Duration = Duration::from_secs(15);

#[derive(Clone, PartialEq, Debug)]
enum Row {
    Head(String),
    /// Its place in `items`.
    Item(usize),
}

/// Somebody gives a bind another key.
#[derive(Clone, Debug)]
enum Catch {
    /// The next key is it.
    Wait(Bind),
    /// The key is of something else: this one all the same?
    Sure(Bind, String),
}

/// A file, what was in it before it was changed, and whether it was.
#[derive(Clone)]
struct Did {
    file: PathBuf,
    was: String,
    changed: bool,
}

struct Settings {
    config: Config,
    accent: Rgba,
    uwc: Uwc,
    state: State,
    options: Described,
    binds: Binds,
    /// uwc's config was changed at this time, and it has not told of its keys since; and whether somebody wants to do
    /// something with one of them already.
    asked: Option<(Instant, Option<Key>)>,
    /// How many times uwc still has to tell of its keys: only the last one knows of every change.
    due: u32,
    oblong_file: Option<PathBuf>,
    /// The program of the uwc that runs, to ask whether a config is right.
    checker: PathBuf,

    items: Vec<Item>,
    page: usize,
    search: Field,
    /// The chosen one: which of the rows that show, and the first of those that is in view.
    at: usize,
    top: usize,
    /// Somebody types a value, or chooses from a list.
    field: Option<Field>,
    choice: Option<usize>,
    catch: Option<Catch>,
    /// uwc tells what is done with the mouse, for that.
    picks: bool,
    note: Option<(String, bool)>,

    /// Changed, and not yet in the file.
    waits: Option<(Instant, App, Way, String)>,
    /// Written: does uwc say so too?
    expect: Option<(Way, String)>,
    /// A monitor may show nothing now: how its config was, for when nobody says that it is right.
    confirm: Option<(Instant, Did)>,
    undo: Vec<(App, Did)>,
    quit: bool,
}

impl Settings {
    fn new(uwc: Uwc, oblong_file: Option<PathBuf>, open: &str) -> Self {
        let mut s = Self {
            config: Config::default(),
            accent: [0, 0x55, 0x77, 255],
            checker: crate::uwc::program_of(&uwc),
            uwc,
            state: State::default(),
            options: Described::default(),
            binds: Binds::default(),
            asked: None,
            due: 0,
            oblong_file,
            items: Vec::new(),
            page: 0,
            search: Field::default(),
            at: 0,
            top: 0,
            field: None,
            choice: None,
            catch: None,
            picks: false,
            note: None,
            waits: None,
            expect: None,
            confirm: None,
            undo: Vec::new(),
            quit: false,
        };
        match PAGES.iter().position(|p| !open.is_empty() && p.to_lowercase().starts_with(&open.to_lowercase())) {
            Some(page) => s.page = page,
            None => s.search = Field::new(open.into()),
        }
        s.ask();
        s.refresh();
        s
    }

    /// Whether keys are text: not the ones of the search, which is always there.
    fn in_field(&self) -> bool {
        self.field.is_some()
    }

    fn file(&self, app: App) -> Option<&PathBuf> {
        match app {
            App::Oblong => self.oblong_file.as_ref(),
            App::Uwc => self.options.config.as_ref(),
        }
    }

    fn files(&self, app: App) -> Option<Files> {
        let make = if app == App::Oblong { Files::oblong } else { Files::uwc };
        self.file(app).map(|f| make(f))
    }

    /// Everything that is set there.
    fn text(&self, app: App) -> String {
        self.files(app).map_or(String::new(), |f| f.text())
    }

    fn main_text(&self, app: App) -> String {
        self.file(app).and_then(|f| config::read_text(f).ok().flatten()).unwrap_or_default()
    }

    /// Whether `way` is set in the file itself, which our changes go over.
    fn is_under(&self, app: App, way: &Way) -> bool {
        edit::get(&self.main_text(app), way).is_some()
    }

    /// Everything as it is now.
    fn refresh(&mut self) {
        let (own, uwc) = (self.text(App::Oblong), self.text(App::Uwc));
        // (With a mistake in it, oblong goes on with what was there before, and so does this.)
        let file = self.oblong_file.as_deref();
        if let Ok(c) = config::read(file) {
            words::set(&c.language);
            self.config = c;
        }
        let system = file.and_then(config::system).and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut all = Vec::new();
        if self.options.config.is_some() {
            all.extend(model::monitors(&self.state.monitors, &uwc));
            all.extend(model::input(&uwc));
            all.extend(self.binds.items(&uwc));
        }
        all.extend(model::uwc(&self.options));
        all.extend(model::oblong(&own, &system));
        if let Some((_, app, way, value)) = &self.waits {
            if let Some(i) = all.iter_mut().find(|i| i.app == *app && i.way == *way) {
                i.value.clone_from(value);
            }
        }
        self.items = all;
        self.at = self.at.min(self.chosen_ones().len().saturating_sub(1));
    }

    /// For uwc's options and keys, as they are after everything that was sent before this.
    fn ask(&mut self) {
        self.uwc.send("describe");
        self.uwc.send("binds");
        self.due += 1;
    }

    /// Whether it changes something that shows.
    fn news(&mut self, n: News) -> bool {
        match n {
            News::Mode(_) => return false,
            News::Accent(c) => return std::mem::replace(&mut self.accent, c) != c,
            News::State(s) => {
                if s.protocol < 2 {
                    let old = t!("This uwc is older than this oblong: only the settings of oblong are here.");
                    self.note = Some((old.into(), true));
                }
                let read = s.config_rev != self.state.config_rev || s.config_error != self.state.config_error;
                let turned = |s: &State| s.monitors.iter().map(|m| (m.name.clone(), m.scale)).collect::<Vec<_>>();
                let monitors = turned(&s) != turned(&self.state);
                if let Some(e) = s.config_error.as_ref().filter(|e| Some(*e) != self.state.config_error.as_ref()) {
                    self.note = Some((t!("uwc's config: {}", e), true));
                }
                self.state = *s;
                if read {
                    self.ask();
                    self.uwc.send("get focus-color");
                }
                if monitors {
                    self.refresh();
                }
                return read || monitors;
            }
            News::Binds(b) => {
                self.binds = *b;
                self.refresh();
                self.due = self.due.saturating_sub(1);
                if self.due > 0 {
                    return true;
                }
                match self.asked.take().and_then(|a| a.1) {
                    Some(Key::Remove) => self.reset(),
                    Some(_) => self.act(),
                    None => (),
                }
            }
            News::Button(b) => {
                self.picks = false;
                self.used(&b);
            }
            News::Described(d) => {
                self.options = *d;
                self.refresh();
                let Some((way, value)) = self.expect.take() else { return true };
                let now = self.items.iter().find(|i| i.app == App::Uwc && i.way == way);
                if now.is_some_and(|i| !same(&i.value, &value) && way[0].name == "options") {
                    let text = t!("It is in the file now, but something after it sets it too: an included file?");
                    self.note = Some((text.into(), true));
                }
            }
        }
        true
    }

    // ---- what shows ---------------------------------------------------------------------------

    fn rows(&self) -> Vec<Row> {
        let words: Vec<String> = self.search.text.to_lowercase().split_whitespace().map(Into::into).collect();
        // 0: its name is what is looked for, 1: something that is said of it.
        let rank = |i: &Item| {
            let heads = [words::known(&i.group), words::known(&i.name)].join(" ");
            let name = format!(
                "{} {} {heads} {}",
                i.name,
                i.group,
                i.way.iter().map(|s| &*s.name).collect::<Vec<_>>().join(" ")
            );
            let page = PAGES[i.page];
            let all = format!("{name} {page} {} {} {}", words::get(page), i.about, i.more).to_lowercase();
            let (name, has) = (name.to_lowercase(), |t: &str| words.iter().all(|w| t.contains(w)));
            if has(&name) {
                Some(0)
            } else {
                has(&all).then_some(1)
            }
        };
        let mut found: Vec<(u8, usize, &str, usize)> = Vec::new();
        for (n, i) in self.items.iter().enumerate() {
            if words.is_empty() && i.page == self.page {
                found.push((0, i.page, &i.group, n));
            } else if let Some(r) = rank(i).filter(|_| !words.is_empty()) {
                found.push((r, i.page, &i.group, n));
            }
        }
        // (Groups in the order in which their first one comes.)
        let first = |g: &str, p| self.items.iter().position(|i| i.page == p && i.group == g);
        found.sort_by_cached_key(|f| (f.0, f.1, first(f.2, f.1)));
        let mut rows = Vec::new();
        let mut last = None;
        for (rank, page, group, n) in found {
            if last != Some((rank, page, group)) {
                last = Some((rank, page, group));
                let group = words::known(group);
                let head =
                    if words.is_empty() { group.into() } else { format!("{}: {group}", words::get(PAGES[page])) };
                rows.push(Row::Head(head));
            }
            rows.push(Row::Item(n));
        }
        rows
    }

    /// The items among the rows, in their order.
    fn chosen_ones(&self) -> Vec<usize> {
        let item = |r: Row| if let Row::Item(i) = r { Some(i) } else { None };
        self.rows().into_iter().filter_map(item).collect()
    }

    fn chosen(&self) -> Option<&Item> {
        self.chosen_ones().get(self.at).map(|i| &self.items[*i])
    }

    /// The choices that are open, and which of them is chosen.
    fn choices(&self) -> Option<(&[String], usize)> {
        match (&self.chosen()?.kind, self.choice) {
            (Kind::Words(w), Some(at)) => Some((w, at)),
            _ => None,
        }
    }

    // ---- what is done -------------------------------------------------------------------------

    fn go(&mut self, to: usize) {
        if let Some(a) = &mut self.asked {
            a.1 = None;
        }
        self.at = to.min(self.chosen_ones().len().saturating_sub(1));
        (self.field, self.choice, self.catch) = (None, None, None);
        self.forget_note();
    }

    fn forget_note(&mut self) {
        if self.confirm.is_none() {
            self.note = None;
        }
    }

    fn open_page(&mut self, page: usize) {
        self.save();
        (self.page, self.search, self.top) = (page, Field::default(), 0);
        self.go(0);
    }

    fn key(&mut self, e: &KeyEvent, held: Modifiers) {
        if let Some(f) = &mut self.field {
            match e.keysym {
                Keysym::Escape => self.field = None,
                Keysym::Return | Keysym::KP_Enter => self.typed(),
                _ => drop(f.key(e, held)),
            }
            return;
        }
        let k = key(e.keysym, held, true);
        if let Some(Catch::Sure(bind, to)) = &self.catch {
            let (bind, to) = (bind.clone(), to.clone());
            match k {
                Some(Key::Choose) => self.give(&bind, Some(&to)),
                Some(Key::Close) => (self.catch, self.note) = (None, None),
                _ => (),
            }
            return;
        }
        if let Some((words, at)) = self.choices() {
            let (n, chosen) = (words.len(), words[at].clone());
            match k {
                Some(Key::Close) => self.choice = None,
                Some(Key::Choose) => {
                    self.choice = None;
                    self.put(chosen);
                }
                Some(k) => self.choice = step(at, n, k).or(Some(at)),
                None => (),
            }
            return;
        }
        if self.confirm.is_some() && matches!(k, Some(Key::Choose | Key::Close)) {
            return self.confirmed(k == Some(Key::Choose));
        }
        let n = self.chosen_ones().len();
        match e.keysym {
            Keysym::Tab if !held.shift => return self.open_page((self.page + 1) % PAGES.len()),
            Keysym::ISO_Left_Tab | Keysym::Tab => return self.open_page((self.page + PAGES.len() - 1) % PAGES.len()),
            Keysym::Left | Keysym::KP_Left => return self.change(if held.shift { -10.0 } else { -1.0 }),
            Keysym::Right | Keysym::KP_Right => return self.change(if held.shift { 10.0 } else { 1.0 }),
            Keysym::z if held.ctrl => return self.back(),
            _ => (),
        }
        match k {
            Some(Key::Close) if !self.search.text.is_empty() => {
                self.search = Field::default();
                self.go(0);
            }
            Some(Key::Close) => self.quit = true,
            Some(Key::Choose) => self.act(),
            Some(Key::Remove) => self.reset(),
            Some(Key::Up) => self.go(self.at.saturating_sub(10)),
            Some(Key::Down) => self.go(self.at + 10),
            Some(k) => self.go(step(self.at, n, k).unwrap_or(self.at)),
            None => {
                if self.search.key(e, held) {
                    self.top = 0;
                    self.go(0);
                }
            }
        }
    }

    /// Whether this has to wait until uwc has told how its keys are now. It does not take long.
    fn too_early(&mut self, k: Key) -> bool {
        // (Nothing: what is looked for may be the one that uwc is about to tell of.)
        let key = self.chosen().is_none_or(|i| matches!(i.kind, Kind::Key(_)));
        match &mut self.asked {
            Some((since, then)) if key && since.elapsed() < Duration::from_secs(1) => {
                *then = Some(k);
                true
            }
            _ => false,
        }
    }

    /// Enter, or a click on the value.
    fn act(&mut self) {
        if self.too_early(Key::Choose) {
            return;
        }
        let Some(i) = self.chosen() else { return };
        match &i.kind {
            Kind::Flag => self.change(if i.value == "true" { -1.0 } else { 1.0 }),
            Kind::Words(w) => self.choice = Some(w.iter().position(|w| *w == i.value).unwrap_or(0)),
            Kind::List => self.field = Some(Field::new(model::bare(&i.value))),
            Kind::Key(b) => return self.catch(*b.clone()),
            _ => self.field = Some(Field::new(model::plain(&i.value))),
        }
        self.forget_note();
    }

    /// An arrow key: less or more.
    fn change(&mut self, by: f64) {
        let Some(i) = self.chosen() else { return };
        let value = match &i.kind {
            Kind::Flag => (by > 0.0).to_string(),
            Kind::Number { min, max, step } => {
                let now = i.value.parse::<f64>().unwrap_or(*min);
                // (On a round number, and without what computers make of a tenth.)
                let new = ((now / step + by).round() * step).clamp(*min, *max);
                ((new * 1000.0).round() / 1000.0).to_string()
            }
            Kind::Time { never } => match model::longer(&model::plain(&i.value), by, *never) {
                Some(t) => edit::quoted(&t),
                None => return,
            },
            // (One after the other would go through all that a monitor can do.)
            Kind::Words(_) if i.way.last().is_some_and(|w| w.name == "mode") => return self.act(),
            Kind::Words(w) => {
                let at = w.iter().position(|w| *w == i.value).unwrap_or(0);
                w[step(at, w.len(), if by > 0.0 { Key::Next } else { Key::Previous }).unwrap_or(at)].clone()
            }
            Kind::Color | Kind::Text | Kind::List => return self.act(),
            Kind::Key(_) | Kind::Command => return,
        };
        if value != i.value {
            self.put(value);
        }
    }

    /// Enter after typing.
    fn typed(&mut self) {
        let Some((f, i)) = self.field.clone().zip(self.chosen()) else { return };
        if i.kind == Kind::Command {
            self.field = None;
            if !f.text.trim().is_empty() {
                self.catch(Bind::command(f.text.trim()));
            }
            return;
        }
        match i.kind.read(&f.text) {
            Ok(value) => {
                self.put(value);
                // (Not taken: it is there to be made right.)
                if self.save() {
                    self.field = None;
                }
            }
            Err(e) => self.note = Some((e, true)),
        }
    }

    /// The next key that is pressed is for this one.
    fn catch(&mut self, bind: Bind) {
        self.save();
        let mouse = self.state.protocol >= 9;
        let text = match bind.with() {
            With::Button if mouse => {
                t!("Hold Super, Ctrl or Alt and press the button of the mouse for it, here.   Escape: as it was")
            }
            With::Button => {
                t!("This is for a button of the mouse, and this uwc is too old to tell which.   Escape: as it was")
            }
            _ if bind.mode.is_some() => t!("Press the key for it.   Escape: as it was"),
            With::Any if mouse => {
                t!("Press the key for it, or use the mouse here, with Super, Ctrl or Alt.   Escape: as it was")
            }
            _ => t!("Press the key for it, with Super, Ctrl or Alt.   Escape: as it was"),
        };
        let mut text = text.to_string();
        if bind.key.is_some() {
            text = text + "   " + t!("Delete: no key");
        }
        self.note = Some((text, false));
        self.catch = Some(Catch::Wait(bind));
    }

    /// Whether every key has to come here, those of uwc too.
    fn wants_all_keys(&self) -> bool {
        matches!(self.catch, Some(Catch::Wait(_)))
    }

    /// Lets uwc tell what is done with the mouse over this window, for as long as it is waited for.
    fn pick(&mut self) {
        let waits = match &self.catch {
            Some(Catch::Wait(b)) => b.with() != With::Key && self.state.protocol >= 9,
            _ => false,
        };
        let me = |w: &&crate::uwc::Window| w.focused && w.app_id == "oblong-settings";
        let id = self.state.windows.iter().find(me).map(|w| w.id).filter(|_| waits);
        if id.is_some() != self.picks {
            self.picks = id.is_some();
            self.uwc.send(&format!("pick-button {}", id.map_or("off".into(), |i| i.to_string())));
        }
    }

    /// A button or the wheel, when a key was waited for.
    fn used(&mut self, button: &str) {
        let Some(Catch::Wait(bind)) = self.catch.clone() else { return };
        let held = |m| button.contains(m);
        if button.starts_with("Shift+") && !held("MouseBack") && !held("MouseForward") {
            let text = t!("Programs need that one: hold Super, Ctrl or Alt with it.   Escape: as it was");
            return self.note = Some((text.into(), true));
        }
        if bind.with() == With::Button && held("Wheel") {
            let text =
                t!("This goes on for as long as a button is held: the wheel cannot do that.   Escape: as it was");
            return self.note = Some((text.into(), true));
        }
        let key = self.binds.on_mouse(button);
        self.settle(&bind, &[key]);
    }

    /// The key that was waited for: what is on it, and what it gives with the modifiers that are held.
    fn caught(&mut self, on_it: Keysym, gives: Keysym, held: Modifiers) {
        let Some(Catch::Wait(bind)) = self.catch.clone() else { return };
        if gives.is_modifier_key() || on_it.is_modifier_key() {
            return;
        }
        let bare = !held.logo && !held.ctrl && !held.alt;
        let ends = [Keysym::Escape, Keysym::Delete, Keysym::KP_Delete, Keysym::BackSpace].contains(&gives);
        // (In a mode nobody types: there a letter alone is a key.)
        if bare && (ends || (bind.mode.is_none() && !binds::alone(gives) && !binds::alone(on_it))) {
            match gives {
                Keysym::Escape => (self.catch, self.note) = (None, None),
                Keysym::Delete | Keysym::KP_Delete | Keysym::BackSpace if bind.key.is_some() => self.give(&bind, None),
                _ => {
                    let text = t!("That key alone is for typing: hold Super, Ctrl or Alt with it.   Escape: as it was");
                    self.note = Some((text.into(), true));
                }
            }
            return;
        }
        if bind.with() == With::Button {
            let text = t!("This is for a button of the mouse, with Super, Ctrl or Alt.   Escape: as it was");
            return self.note = Some((text.into(), true));
        }
        let keys = self.binds.pressed(on_it, gives, held);
        self.settle(&bind, &keys);
    }

    /// It is to be on the first of these, which are all the same one.
    fn settle(&mut self, bind: &Bind, keys: &[String]) {
        let Some(to) = keys.first() else { return };
        if keys.iter().any(|k| self.binds.same(k, bind)) {
            (self.catch, self.note) = (None, None);
        } else if let Some((to, other)) = self.binds.on(keys, bind) {
            let key = self.binds.shown(to);
            let text = t!("{} is of \"{}\", which will have no key.   Enter: yes   Escape: as it was", key, other);
            self.note = Some((text, true));
            self.catch = Some(Catch::Sure(bind.clone(), to.clone()));
        } else {
            self.give(bind, Some(to));
        }
    }

    /// Writes it. `to`: None is no key.
    fn give(&mut self, bind: &Bind, to: Option<&str>) {
        self.catch = None;
        let binds = self.binds.clone();
        // (`binds` without `defaults=true` means: only these. Ours then has to say so as well.)
        let only = binds::only_in(&self.main_text(App::Uwc));
        let change = |text: &str| {
            let new = binds.moved(text, bind, to)?;
            Ok(if only { new.replace("binds defaults=true {", "binds {") } else { new })
        };
        let any = |t: &str| binds::any_in(t, bind.mode.as_deref());
        self.note = match self.edit(App::Uwc, any, change) {
            Ok(did) => {
                self.keep_too(&did.file, change);
                None
            }
            Err(e) if e.read_only => {
                Some((t!("{}. To have it, put this there: {}", e.what, self.binds.told(bind, to)), true))
            }
            Err(e) => Some((e.what, true)),
        };
        self.refresh();
    }

    /// The chosen one is this from now on.
    fn put(&mut self, value: String) {
        let Some(i) = self.chosen_ones().get(self.at).copied() else { return };
        let i = &mut self.items[i];
        let (app, way) = (i.app, i.way.clone());
        i.value.clone_from(&value);
        if self.waits.as_ref().is_some_and(|w| (w.1, &w.2) != (app, &way)) {
            self.save();
        }
        self.waits = Some((Instant::now() + REST, app, way, value));
        self.forget_note();
    }

    /// Writes what waits for that. Whether nothing was wrong with it.
    fn save(&mut self) -> bool {
        let Some((_, app, way, value)) = self.waits.take() else { return true };
        // (Nothing is what it is without the line.)
        let set = |text: &str| if value == "\"\"" { edit::unset(text, &way) } else { edit::set(text, &way, &value) };
        let risky =
            way[0].name == "monitor" && way.last().is_some_and(|w| w.name != "vrr" && !w.name.starts_with("hdr"));
        let mut good = true;
        match self.edit(app, |t| edit::get(t, &way).is_some(), set) {
            Ok(did) => {
                if risky {
                    let did = self.confirm.take().map_or(did, |c| c.1);
                    self.confirm = Some((Instant::now() + KEEP, did));
                } else {
                    self.keep_too(&did.file, set);
                }
                self.expect = (app == App::Uwc).then_some((way, value));
            }
            Err(e) if e.read_only => self.only_now(app, &way, &value, &e.what),
            Err(e) => (self.note, good) = (Some((e.what, true)), false),
        }
        self.refresh();
        good
    }

    /// The file cannot be changed: then it is like this until it is read again.
    fn only_now(&mut self, app: App, way: &Way, value: &str, why: &str) {
        let line = model::line(way, value);
        let done = match (app, &way[..]) {
            (App::Oblong, _) => crate::ipc::ask(&format!("set {line}")).is_ok(),
            (App::Uwc, [options, one]) if options.name == "options" => {
                self.uwc.send(&format!("set {} {value}", one.name));
                self.uwc.send("describe");
                true
            }
            _ => false,
        };
        let text = if app == App::Uwc {
            // (With that line there is a file that we can change.)
            t!("{}. To change it here and keep it, put this at its end once: {}", why, files::include())
        } else if done {
            t!("{}. It is like this only for now; to keep it, put this there: {}", why, line)
        } else {
            t!("{}. To have it, put this there: {}", why, line)
        };
        self.note = Some((text, true));
    }

    /// Changes a file: ours if the config is not for us to change, or if that is where `set` finds it.
    fn edit(
        &mut self,
        app: App,
        set: impl Fn(&str) -> bool,
        how: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Did, edit::Wrong> {
        let files = self.files(app).ok_or("there is no place for a config")?;
        self.edit_file(app, files.target(set), how)
    }

    fn edit_file(
        &mut self,
        app: App,
        file: &Path,
        how: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Did, edit::Wrong> {
        // (One that is there but cannot be read is not an empty one.)
        let was = config::read_text(file)?.unwrap_or_default();
        let new = how(&was)?;
        let did = Did { file: file.into(), changed: new != was, was };
        if did.changed {
            self.write(app, file, &new)?;
            self.undo.push((app, did.clone()));
        }
        Ok(did)
    }

    /// What has nothing to do with the picture stays if that goes back.
    fn keep_too(&mut self, file: &Path, how: impl Fn(&str) -> Result<String, String>) {
        if let Some((_, did)) = self.confirm.as_mut().filter(|c| c.1.file == file) {
            if let Ok(new) = how(&did.was) {
                did.was = new;
            }
        }
    }

    fn write(&mut self, app: App, file: &Path, new: &str) -> Result<(), edit::Wrong> {
        let (checker, files) = (self.checker.clone(), self.files(app));
        edit::write(file, new, |to| match (app, files) {
            (App::Oblong, Some(files)) => files.check(file, new),
            (App::Oblong, None) => Ok(()),
            (App::Uwc, _) => check(&checker, to),
        })?;
        if app == App::Uwc {
            // (It would notice by itself, but not at a time that is known here.)
            self.uwc.send("reload");
            self.ask();
            self.asked = Some((Instant::now(), None));
        }
        Ok(())
    }

    /// The chosen one as if nobody had set it.
    fn reset(&mut self) {
        self.waits = None;
        if self.too_early(Key::Remove) {
            return;
        }
        let Some(i) = self.chosen() else { return };
        if let Kind::Key(bind) = &i.kind {
            let (bind, binds, name) = (bind.clone(), self.binds.clone(), i.name.clone());
            let change = |text: &str| binds.back(text, &bind);
            let any = |t: &str| binds::any_in(t, bind.mode.as_deref());
            self.note = Some(match self.edit(App::Uwc, any, change) {
                Ok(did) if !did.changed => (t!("{}: this key is not in your config", name), false),
                Ok(did) => {
                    self.keep_too(&did.file, change);
                    (t!("{} is as it comes", name), false)
                }
                Err(e) => (e.what, true),
            });
            return self.refresh();
        }
        let (app, way, name, default) = (i.app, i.way.clone(), i.name.clone(), i.default.clone());
        let to = if default.is_empty() { String::new() } else { format!(": {}", i.show(&default)) };
        let is_set = |t: &str| edit::get(t, &way).is_some();
        // (What the config says cannot be taken out of it: then ours says what it is without.)
        let files = self.files(app);
        let ours = files.as_ref().is_some_and(|f| f.is_ours(f.target(is_set)));
        let hidden = ours && self.is_under(app, &way) && !default.is_empty();
        let back = files.as_ref().and_then(|f| f.changes.as_ref()).and_then(|f| config::read_text(f).ok().flatten());
        let fixed = hidden && !back.is_some_and(|t| is_set(&t));
        let unset = |text: &str| if fixed { edit::set(text, &way, &default) } else { edit::unset(text, &way) };
        match self.edit(app, is_set, unset) {
            Ok(did) if !did.changed => self.note = Some((t!("{} is not in your config", name), false)),
            Ok(did) => {
                if way[0].name != "monitor" {
                    self.keep_too(&did.file, unset);
                }
                self.note = if hidden && !fixed {
                    Some((t!("{} is as your config says", name), false))
                } else {
                    Some((t!("{} is as it comes", name) + &to, false))
                };
            }
            Err(e) if e.read_only => self.only_now(app, &way, &default, &e.what),
            Err(e) => self.note = Some((e.what, true)),
        }
        self.refresh();
    }

    /// Ctrl+Z.
    fn back(&mut self) {
        self.save();
        self.confirm = None;
        let Some((app, did)) = self.undo.pop() else {
            self.note = Some((t!("There is nothing to undo.").into(), false));
            return;
        };
        match self.edit_file(app, &did.file, |_| Ok(did.was.clone())) {
            Ok(_) => {
                self.undo.pop();
                self.note = Some((t!("Undone.").into(), false));
            }
            Err(e) => self.note = Some((e.what, true)),
        }
        self.refresh();
    }

    fn confirmed(&mut self, right: bool) {
        let Some((_, did)) = self.confirm.take() else { return };
        self.note = None;
        if !right {
            if let Err(e) = self.edit_file(App::Uwc, &did.file, |_| Ok(did.was.clone())) {
                self.note = Some((e.what, true));
            }
            self.refresh();
        }
    }

    /// The window closes. Nobody has said that the picture is right then: it may be closed because there is none.
    fn close(&mut self) {
        self.save();
        self.confirmed(false);
    }

    /// Does what it is time for. Returns when there is something to do again.
    fn tick(&mut self, now: Instant) -> Option<Instant> {
        if self.waits.as_ref().is_some_and(|w| now >= w.0) {
            self.save();
        }
        if let Some((until, _)) = &self.confirm {
            let left = until.saturating_duration_since(now).as_secs_f32().ceil();
            if left > 0.0 {
                let text = t!("Is the picture right? Enter keeps it. Without that it goes back in {} s.", left);
                self.note = Some((text, false));
            } else {
                self.confirmed(false);
            }
        }
        let second = self.confirm.as_ref().map(|_| now + Duration::from_millis(500));
        self.waits.as_ref().map(|w| w.0).into_iter().chain(second).min()
    }
}

/// Whether these mean the same: a color can be written in more than one way.
fn same(a: &str, b: &str) -> bool {
    let color = |s: &str| rgba(s.trim_matches('"'));
    a == b || model::plain(a) == model::plain(b) || color(a).is_some_and(|c| Some(c) == color(b))
}

/// What the uwc that runs says about a config. (If it cannot be asked: it will say so itself.)
pub fn check(uwc: &PathBuf, file: &Path) -> Result<(), String> {
    let Ok(out) = std::process::Command::new(uwc).arg("-t").arg("-c").arg(file).output() else { return Ok(()) };
    if out.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    let name = file.display().to_string();
    let lines: Vec<_> = said
        .lines()
        .filter(|l| !l.starts_with("xkbcommon"))
        .map(|l| l.replace(&format!("{name}:"), "").trim().to_string())
        .collect();
    Err(t!("uwc would not take that: {}", lines.join(" ")))
}

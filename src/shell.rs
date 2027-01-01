//! What is on the screen now, and what changes it: uwc, the pointer, the keyboard, the time, the config, commands.
//!
//! `turn` runs after everything that happened. It works out which panels there should be, makes and drops them, and
//! draws those that look different. Nothing else decides about that, so nothing can be forgotten.

mod canvas;
mod clips;
mod game;
mod idle;
mod levels;
mod lists;
mod notes;
mod power;
mod presets;
mod record;
mod rules;
mod services;
mod shots;
mod stays;
mod timers;
mod wallpaper;

use std::collections::HashMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use smithay_client_toolkit::activation::ActivationState;
use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::reexports::calloop::generic::{Generic, NoIoDrop};
use smithay_client_toolkit::reexports::calloop::{channel::Sender, Interest, LoopHandle, Mode, PostAction, Readiness};
use smithay_client_toolkit::reexports::client::protocol::{wl_keyboard, wl_output::WlOutput, wl_pointer};
use smithay_client_toolkit::reexports::client::QueueHandle;
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, Layer};
use smithay_client_toolkit::shm::{slot::SlotPool, Shm};

use crate::apps::{self, App};
use crate::bar::{self, Action, Contents, Facts};
use crate::config::{Color, Config, Rgba};
use crate::controls;
use crate::draw::{Fonts, Rect};
use crate::ipc::Request;
use crate::keys::{key, step, Key};
use crate::launcher::{self, Launcher, Then};
use crate::light::Ask;
use crate::map;
use crate::night::Night;
use crate::panel::{Kind, Maker, Panel, Place};
use crate::sound::{Side, Sound};
use crate::uwc::{Monitor, News, State, Uwc};
use crate::white::Whites;
pub use lists::Click;
pub use notes::Ticket;
pub use record::recorder;
pub use shots::Of;

/// How long the bar waits for a pointer that touched the edge, or has just left it.
const LEAVE: Duration = Duration::from_millis(400);
const MESSAGE: Duration = Duration::from_secs(12);
/// The bar's contents move by one step in this time (`shift`).
const STEP: u64 = 120;
/// For uwc: what stands for the screen while a part of it is chosen has to be there at once, and to be gone at once.
const FROZEN: &str = r#"rule { match namespace="oblong-screenshot"; layer-ms 0 }"#;
/// One step of a wheel. A touchpad sends many small ones.
const NOTCH: f64 = 15.0;

/// The pointer: on which panel, and where there.
#[derive(Clone, PartialEq)]
pub struct At {
    pub kind: Kind,
    pub output: String,
    pub p: (f32, f32),
}

#[derive(Default)]
struct Custom {
    asked: Option<Instant>,
    busy: bool,
    run: String,
}

/// A line at the top of the screen.
struct Message {
    text: String,
    until: Instant,
    /// What a click on it opens.
    opens: Option<PathBuf>,
}

/// The launcher while it is there.
struct Search {
    it: Launcher,
    output: String,
    used: Instant,
}

pub struct Shell {
    pub handle: LoopHandle<'static, Shell>,
    qh: QueueHandle<Shell>,
    pub activation: Option<ActivationState>,
    /// Of the last press of a key or a button.
    pub serial: Option<u32>,
    pub registry: RegistryState,
    pub seats: SeatState,
    pub outputs: OutputState,
    pub shm: Shm,
    pub make: Maker,
    pub pool: SlotPool,
    pub pointer: Option<wl_pointer::WlPointer>,
    pub keyboard: Option<wl_keyboard::WlKeyboard>,
    pub modifiers: Modifiers,
    pub uwc: Uwc,
    pub results: Sender<(String, String)>,
    pub quit: bool,
    pub panels: Vec<Panel>,
    pub at: Option<At>,
    fonts: Fonts,
    state: State,
    accent: Rgba,

    file: Option<PathBuf>,
    config: Config,
    broken: Option<String>,
    /// When the config was written last; it is read when that is a moment ago.
    pub written: Option<Instant>,

    /// Mod is down since then.
    held: Option<Instant>,
    /// The bar is on this monitor until then, whatever else.
    linger: Option<(String, Instant)>,
    /// `oblong bar`: whether it is always there, whatever the config says.
    kept: Option<bool>,
    contents: HashMap<String, (Contents, f32)>,
    custom: HashMap<String, Custom>,
    printed: HashMap<String, String>,
    map: Option<canvas::Map>,
    pub wallpapers: wallpaper::Wallpapers,
    rules: rules::Rules,
    bringing: presets::Bringing,
    game: game::Game,
    search: Option<Search>,
    message: Option<Message>,
    controls: Option<levels::Controls>,
    notices: notes::Notices,
    pub idle: idle::Idle,
    power: Option<power::Menu>,
    /// Of programs that need more rights; the first one shows.
    questions: Vec<power::Question>,
    pub lists: lists::Lists,
    pub clips: clips::Clips,
    pub shots: shots::Shots,
    pub record: record::Record,
    pub media: services::Playing,
    pub profiles: services::Power,
    battery: Option<crate::battery::Battery>,
    calendar: Option<services::Month>,
    timers: timers::Timers,
    stays: stays::Stays,
    /// Where in the bar the click is that is being handled.
    near: Option<f32>,
    /// Whether it asks here.
    polkit: bool,
    /// What is said about their passwords.
    pub checks: Option<Sender<(String, crate::pam::Said)>>,
    /// The slider that shows until then: of which monitor, and of what.
    level: Option<(String, controls::Level, Instant)>,
    /// None: there is no sound server, and it is tried again at `sound_next`.
    sound: Option<Sound>,
    sound_next: Instant,
    sound_wait: Duration,
    ask_light: mpsc::Sender<Ask>,
    /// How bright every monitor is, or why that is not known.
    lights: HashMap<String, Result<f32, String>>,
    /// The same in HDR mode, and when to write that down.
    whites: Whites,
    whites_due: Option<Instant>,
    pub night: Night,
    /// It is on: for whom it is drawn.
    night_on: bool,
    /// What is left of scrolling that was no whole step.
    scrolled: f64,
}

/// The parts that main.rs gets from Wayland.
pub struct Parts {
    pub registry: RegistryState,
    pub seats: SeatState,
    pub outputs: OutputState,
    pub shm: Shm,
    pub make: Maker,
    pub pool: SlotPool,
}

impl Shell {
    pub fn new(
        p: Parts,
        handle: LoopHandle<'static, Self>,
        qh: QueueHandle<Self>,
        uwc: Uwc,
        file: Option<PathBuf>,
        results: Sender<(String, String)>,
        ask_light: mpsc::Sender<Ask>,
    ) -> Self {
        let mut s = Self {
            handle,
            qh,
            activation: None,
            serial: None,
            registry: p.registry,
            seats: p.seats,
            outputs: p.outputs,
            shm: p.shm,
            make: p.make,
            pool: p.pool,
            pointer: None,
            keyboard: None,
            modifiers: Modifiers::default(),
            uwc,
            results,
            quit: false,
            panels: Vec::new(),
            at: None,
            fonts: Fonts::new(),
            state: State::default(),
            accent: [0, 0x55, 0x77, 255],
            file,
            config: Config::default(),
            broken: None,
            written: None,
            held: None,
            linger: None,
            kept: None,
            contents: HashMap::new(),
            custom: HashMap::new(),
            printed: HashMap::new(),
            map: None,
            wallpapers: Default::default(),
            rules: Default::default(),
            bringing: Default::default(),
            game: Default::default(),
            search: None,
            message: None,
            controls: None,
            notices: notes::Notices::default(),
            idle: idle::Idle::default(),
            power: None,
            questions: Vec::new(),
            lists: lists::Lists::default(),
            clips: clips::Clips::default(),
            shots: shots::Shots::default(),
            record: record::Record::default(),
            media: services::Playing::default(),
            profiles: services::Power::default(),
            battery: None,
            calendar: None,
            timers: timers::Timers::default(),
            stays: stays::Stays::default(),
            near: None,
            polkit: false,
            checks: None,
            level: None,
            sound: None,
            sound_next: Instant::now(),
            sound_wait: Duration::ZERO,
            ask_light,
            lights: HashMap::new(),
            whites: Whites::read(),
            whites_due: None,
            night: Night::default(),
            night_on: false,
            scrolled: 0.0,
        };
        // (It shows what is wrong. Until that is right, there is what the system says.)
        if s.reload().is_err() {
            s.change(crate::config::under(s.file.as_deref()).unwrap_or_default());
        }
        s
    }

    // ---- the config ---------------------------------------------------------------------------

    pub fn reload(&mut self) -> Result<(), String> {
        self.written = None;
        match crate::config::read(self.file.as_deref()) {
            Ok(c) => {
                (self.broken, self.message) = (None, None);
                self.change(c);
                Ok(())
            }
            Err(e) => {
                eprintln!("oblong: {e}");
                self.tell(e.clone(), None);
                self.broken = Some(e.clone());
                self.redraw();
                Err(e)
            }
        }
    }

    fn change(&mut self, c: Config) {
        crate::words::set(&c.language);
        let items = &c.bar.items;
        self.printed.retain(|name, _| items.get(name).is_some_and(|i| i.run.is_some()));
        // One whose command changed is asked again.
        self.custom.retain(|name, was| {
            let own = crate::stats::ITEMS.contains(&name.as_str()) && was.run.is_empty();
            items.get(name).is_some_and(|i| i.run.as_ref() == Some(&was.run) || (own && i.run.is_none()))
        });
        if c != self.config {
            let private = c.notifications.private != self.config.notifications.private;
            if c.bar.show != self.config.bar.show {
                self.kept = None;
            }
            self.config = c;
            if private {
                self.hide_notes();
            }
            // They are made again: their size and place may be others.
            self.panels.clear();
            self.contents.clear();
        }
        self.fonts.set(&self.config.font);
        self.tell_looks();
    }

    /// Whether notifications are in pictures of the screen. (Not where there are none: uwc leaves them out.)
    fn hide_notes(&mut self) {
        for name in ["oblong-notifications", "oblong-inbox"] {
            let hide = self.config.notifications.private;
            self.uwc.send(&format!("rule {{ match namespace=\"{name}\"; hide-from-capture {hide}; }}"));
        }
    }

    /// Writes down the font for the login screen.
    fn tell_looks(&self) {
        let dir = crate::looks::dir();
        let Some(family) = self.fonts.family().filter(|_| dir.is_dir()) else { return };
        if let Ok(user) = crate::pam::name_of(crate::pam::me()) {
            crate::looks::tell(&dir, &user.to_string_lossy(), family, self.config.font_size);
        }
    }

    fn redraw(&mut self) {
        self.contents.clear();
        self.panels.iter_mut().for_each(|p| p.dirty = true);
    }

    // ---- what happens -------------------------------------------------------------------------

    pub fn news(&mut self, news: News) {
        match news {
            News::Described(d) => {
                self.rules.is(d.config.as_ref());
                self.wallpaper_is(&d);
            }
            News::Mode(m) => self.wallpaper_mode(&m),
            News::Binds(all) => self.keys_are(all.lines),
            News::Button(_) => (),
            News::Accent(c) => {
                if std::mem::replace(&mut self.accent, c) != c {
                    self.redraw();
                }
            }
            News::State(mut new) => {
                for m in &mut new.monitors {
                    if let Some(hdr) = &mut m.hdr {
                        hdr.white = self.whites.told(&m.name, hdr.white, Instant::now());
                    }
                }
                let first = self.state.monitors.is_empty();
                if first {
                    self.meet(&new);
                }
                if new.config_rev != self.state.config_rev || first {
                    self.uwc.send("get focus-color");
                    // (It is gone when uwc has read its config again. An older uwc does not know it, and says no.)
                    self.uwc.send(FROZEN);
                    self.hide_notes();
                    self.wallpapers_again();
                    self.ask_keys();
                }
                match (new.mod_held == Some(true), self.held) {
                    (true, None) => self.held = Some(Instant::now()),
                    (false, Some(_)) => self.held = None,
                    _ => (),
                }
                if let (Some(was), Some(is)) = (self.state.monitor(&new.selmon), new.monitor(&new.selmon)) {
                    if was.shown() != is.shown() && self.config.bar.show.tag_switch {
                        self.linger = Some((new.selmon.clone(), Instant::now() + self.config.bar.linger));
                    }
                }
                if *new != self.state {
                    let names = |s: &State| s.monitors.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
                    let others = names(&new) != names(&self.state);
                    self.dirty(Kind::Canvas);
                    self.dirty(Kind::Controls);
                    self.dirty(Kind::Level);
                    self.state = *new;
                    self.whites_again();
                    if others {
                        self.lights.clear();
                        self.look();
                    }
                }
            }
        }
    }

    /// The first that uwc says: whether it is one that this oblong can work with.
    fn meet(&mut self, uwc: &State) {
        let version = uwc.version.as_deref().unwrap_or("?");
        eprintln!("oblong: uwc {version}, protocol {}", uwc.protocol);
        if let Some(what) = uwc.missing() {
            self.say(t!("uwc is older than this oblong: {}", what));
        }
        if let Err(e) = crate::pam::service() {
            self.say(t!("the screen cannot be locked: {}", e));
        }
        if uwc.protocol >= 4 {
            self.greet_with_keys(&uwc.selmon);
        }
    }

    pub fn printed(&mut self, name: &str, text: String) {
        if let Some(c) = self.custom.get_mut(name) {
            c.busy = false;
            self.printed.insert(name.into(), text);
        }
    }

    pub fn asked(&mut self, mut from: UnixStream) {
        let Some(line) = crate::ipc::read(&from) else { return };
        let answer = match Request::parse(&line).and_then(|r| match r {
            Request::Choose(c) => self.choose(c, &from).map(|()| None),
            r => self.request(r).map(Some),
        }) {
            // (It comes later.)
            Ok(None) => return,
            Ok(Some(s)) => s,
            Err(e) => format!("error: {e}\n"),
        };
        let _ = from.write_all(answer.as_bytes());
    }

    fn request(&mut self, r: Request) -> Result<String, String> {
        match r {
            Request::Bar(on) => {
                self.kept = Some(on.unwrap_or(!self.always()));
                self.game.hides_bar = false;
                self.linger = None;
            }
            Request::Launcher => self.toggle_search(),
            Request::Canvas => self.toggle_map(&self.state.selmon.clone()),
            Request::Controls => self.toggle_controls(&self.state.selmon.clone()),
            Request::Level(l, change) => self.change_level(l, change)?,
            Request::Hdr(on) => self.set_hdr(&self.state.selmon.clone(), on)?,
            Request::Night(on) => self.set_night(on)?,
            Request::Notifications => self.toggle_inbox(&self.state.selmon.clone()),
            Request::Dismiss => self.dismiss(),
            Request::Quiet(on) => self.set_quiet(on),
            Request::Lock => self.lock(),
            Request::Power => self.toggle_power(&self.state.selmon.clone()),
            Request::Clipboard => self.toggle_clipboard(&self.state.selmon.clone())?,
            Request::Keys => self.toggle_keys(&self.state.selmon.clone()),
            Request::Wallpaper(None) => self.toggle_wallpapers(&self.state.selmon.clone())?,
            Request::Wallpaper(Some(0)) => self.random_wallpaper()?,
            Request::Wallpaper(step) => self.ask_wallpaper(step)?,
            Request::Screenshot(of, edit, after) => self.shoot_in(of, edit, after)?,
            Request::Color => self.shoot(Of::Part, shots::For::Color)?,
            Request::Record(None) if self.recording() => self.stop_recording(),
            Request::Record(Some(_)) if self.recording() => return Err("it records already".into()),
            Request::Record(Some(Of::Part)) => self.shoot(Of::Part, shots::For::Recording)?,
            Request::Record(_) => self.record(&self.state.selmon.clone(), None)?,
            Request::Media(d) => self.play(d)?,
            Request::Awake(to) => self.set_awake(to),
            Request::Game(on) => self.set_game(on),
            Request::Timer(t) => return Ok(self.timer(t)),
            Request::Remind(r) => return Ok(self.remind(r)),
            Request::StopReminder => self.forget_reminder(None)?,
            Request::Preset(what) => return self.preset(what),
            Request::Tasks { by_memory } => self.toggle_tasks(&self.state.selmon.clone(), by_memory),
            Request::Presets => self.toggle_presets(&self.state.selmon.clone()),
            Request::Rules => self.toggle_rules(&self.state.selmon.clone())?,
            Request::ReadText => self.shoot(Of::Part, shots::For::Text)?,
            Request::StopTimer => self.stop_timer()?,
            Request::Calendar => self.toggle_calendar(&self.state.selmon.clone()),
            Request::Tray => self.toggle_tray(&self.state.selmon.clone()),
            Request::Network => self.toggle_network(&self.state.selmon.clone())?,
            Request::Bluetooth => self.toggle_bluetooth(&self.state.selmon.clone())?,
            Request::Choose(..) => return Err("nobody waits for what is chosen".into()),
            Request::Set(text) => {
                let c = self.config.with(&text)?;
                self.change(c);
            }
            Request::Reload => self.reload()?,
            Request::Quit => self.quit = true,
            Request::State => {
                let panels = self.panels.iter().filter(|p| p.kind != Kind::Edge).map(|p| {
                    let kind = format!("{:?}", p.kind).to_lowercase();
                    let mut v = serde_json::json!({ "panel": kind, "monitor": p.output, "width": p.size.0,
                        "height": p.size.1, "scale": p.scale });
                    if p.kind == Kind::Bar {
                        let cells = self.contents.get(&p.output).map(|c| &c.0 .0[..]).unwrap_or_default();
                        let cell = |c: &bar::Cell| serde_json::json!({ "text": c.text, "x": c.at.x, "width": c.at.w, "picture": c.picture.is_some(), "map": c.map.is_some() });
                        v["contents"] = cells.iter().map(cell).collect();
                    }
                    if let (Kind::Launcher, Some(s)) = (p.kind, &self.search) {
                        v["typed"] = s.it.typed.clone().into();
                        v["applications"] = s.it.names(self.config.launcher.lines).into();
                        v["chosen"] = s.it.chosen().into();
                    }
                    if let (Kind::Calendar, Some(c)) = (p.kind, &self.calendar) {
                        v["month"] = c.month.strftime("%Y-%m").to_string().into();
                    }
                    if p.kind == Kind::List {
                        v["x"] = p.left.into();
                    }
                    if p.kind == Kind::Controls {
                        v["rows"] = self.rows().iter().map(Self::row_json).collect();
                        v["at"] = self.controls.as_ref().map(|c| c.at(&self.rows())).into();
                    }
                    if let (Kind::Level, Some(r)) = (p.kind, self.level_row()) {
                        v["level"] = Self::row_json(&r);
                    }
                    v
                });
                let v = serde_json::json!({ "panels": panels.collect::<Vec<_>>(), "config_error": self.broken,
                    "levels": self.levels_json(), "notifications": self.notes_json(), "quiet": self.notices.notes.is_quiet(), "game": self.game.on,
                    "list": self.list_json(), "map": self.map_json(), "polkit": self.polkit, "password": self.password_json(), "power": self.power.as_ref().map(|m| self.config.power.show.get(m.at)) });
                return Ok(format!("{v}\n"));
            }
        }
        Ok(String::new())
    }

    fn act(&mut self, a: Action, output: &str) {
        match a {
            Action::Uwc(c) => self.uwc.send(&c),
            Action::Run(c) => {
                let words = ["sh", "-c", &c].map(String::from);
                self.spawn(&words, None);
            }
            Action::Canvas => self.toggle_map(output),
            Action::Oblong(Request::Controls) => self.toggle_controls(output),
            Action::Oblong(Request::Power) => self.toggle_power(output),
            Action::Oblong(Request::Calendar) => self.toggle_calendar(output),
            Action::Oblong(Request::Notifications) => self.toggle_inbox(output),
            Action::Tray(item, click) => self.tray_click(item, click, output),
            Action::Oblong(r) => {
                let done = match r {
                    Request::Tasks { by_memory } => {
                        self.toggle_tasks(output, by_memory);
                        Ok(())
                    }
                    Request::Network => self.toggle_network(output),
                    Request::Bluetooth => self.toggle_bluetooth(output),
                    r => self.request(r).map(drop),
                };
                if let Err(e) = done {
                    self.say(e);
                }
            }
        }
    }

    /// A program of the user's, on its own: it stays when oblong ends.
    fn spawn(&mut self, words: &[String], path: Option<&str>) {
        use std::os::unix::process::CommandExt;
        let Some((program, arguments)) = words.split_first() else { return };
        let mut c = Command::new(program);
        c.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
        // uwc starts Xwayland after its session has given its variables to the services, of which oblong is one.
        if let Some(d) = &self.state.x11_display {
            c.env("DISPLAY", d);
        }
        if let Some(dir) = path.map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(PathBuf::from)) {
            if dir.is_dir() {
                c.current_dir(dir);
            }
        }
        match c.spawn() {
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(e) => self.say(t!("cannot start {}: {}", program, e)),
        }
    }

    pub fn say(&mut self, text: String) {
        eprintln!("oblong: {text}");
        self.tell(text, None);
    }

    /// The same, but there is nothing wrong.
    fn tell(&mut self, text: String, opens: Option<PathBuf>) {
        self.message = Some(Message { text, until: Instant::now() + MESSAGE, opens });
        self.dirty(Kind::Message);
    }

    fn launch(&mut self, app: &App) {
        let mut words = app.command();
        if app.terminal {
            let Some(terminal) = apps::terminal(&self.config.launcher.terminal) else {
                self.say(t!("{} needs a terminal: {} in the config", app.name, "launcher { terminal \"...\"; }"));
                return;
            };
            words.splice(0..0, terminal);
        }
        self.spawn(&words, app.path.as_deref());
    }

    fn toggle_search(&mut self) {
        let was = self.search.take();
        self.close_all();
        if was.is_none() {
            let it = {
                let mut more = launcher::places(&self.state, &self.state.selmon);
                more.extend(launcher::jots(crate::jots::read(&shots::folder(&self.config.launcher.notes))));
                more.extend(launcher::reminders(&self.timers.reminders));
                more.extend(launcher::presets(&crate::presets::read()));
                Launcher::new(more)
            };
            self.search = Some(Search { it, output: self.state.selmon.clone(), used: Instant::now() });
        }
    }

    fn searched(&mut self, then: Then) {
        self.dirty(Kind::Launcher);
        match then {
            Then::Stay => return,
            Then::Close => (),
            Then::Uwc(command) => self.uwc.send(&command),
            Then::Start(app) => self.launch(&app),
            Then::Run(command) => self.spawn(&["sh".into(), "-c".into(), command], None),
            Then::Copy(text) => {
                self.copy(vec![("text/plain;charset=utf-8".into(), text.clone().into_bytes())]);
                self.tell(t!("{} is copied", text), None);
            }
            Then::Jot(text) => match crate::jots::add(&shots::folder(&self.config.launcher.notes), &text) {
                Ok(()) => self.tell(t!("Written down. Type \"note\" in the launcher to see all").into(), None),
                Err(e) => self.say(format!("{}: {e}", self.config.launcher.notes)),
            },
            Then::Unjot(text) => {
                if let Err(e) = crate::jots::remove(&shots::folder(&self.config.launcher.notes), &text) {
                    self.say(format!("{}: {e}", self.config.launcher.notes));
                }
                return;
            }
            Then::Unremind(r) => {
                let _ = self.forget_reminder(Some(&r));
                return;
            }
            Then::Unsave(name) => {
                let _ = self.preset(crate::presets::Do::Forget(name));
                return;
            }
            Then::Ask(Request::Remind(Some(r))) => {
                let when = r.when(&jiff::Zoned::now());
                self.remind(Some(r));
                self.tell(t!("You are reminded: {}", when), None);
            }
            Then::Ask(r) => {
                // (It may open something in its place.)
                let output = self.search.take().map(|s| s.output).unwrap_or_default();
                return self.act(Action::Oblong(r), &output);
            }
        }
        self.search = None;
    }

    fn dirty(&mut self, kind: Kind) {
        self.panels.iter_mut().filter(|p| p.kind == kind).for_each(|p| p.dirty = true);
    }

    /// Of the panels that have the keyboard there is one at a time.
    fn close_all(&mut self) {
        (self.map, self.search, self.controls, self.notices.inbox) = (None, None, None, None);
        (self.power, self.calendar) = (None, None);
        self.close_list();
    }

    // ---- the pointer and the keyboard ---------------------------------------------------------

    pub fn moved(&mut self, to: Option<At>) {
        // (uwc says where it is after every frame: drawing another one for that would never end.)
        if to == self.at {
            return;
        }
        let was = std::mem::replace(&mut self.at, to);
        // On the bar only when another part of it is under the pointer.
        let cell = |a: &Option<At>| {
            let a = a.as_ref().filter(|a| a.kind == Kind::Bar)?;
            self.cell_at(a).map(|c| c.at.x)
        };
        let same = cell(&was) == cell(&self.at);
        for at in [&was, &self.at].into_iter().flatten() {
            if !matches!(
                at.kind,
                Kind::Edge
                    | Kind::Launcher
                    | Kind::Controls
                    | Kind::Inbox
                    | Kind::Power
                    | Kind::Calendar
                    | Kind::Password
                    | Kind::List
                    | Kind::Outside
            ) && !(at.kind == Kind::Bar && same)
                && !(at.kind == Kind::Shot && self.shot_rests())
            {
                if let Some(p) = self.panels.iter_mut().find(|p| p.kind == at.kind && p.output == at.output) {
                    p.dirty = true;
                }
            }
        }
        // Having touched the edge, or having left the bar: it stays for a moment.
        let stays = |a: &&At| matches!(a.kind, Kind::Edge | Kind::Bar);
        if let Some(a) = [self.at.as_ref(), was.as_ref()].into_iter().flatten().find(stays) {
            self.linger = Some((a.output.clone(), Instant::now() + LEAVE));
        }
        // Only where it is moved to: not where it happens to be when a panel opens, or gets another size.
        if let (Some(a), Some(b)) = (&self.at, &was) {
            let mut on = self.panels.iter().filter(|p| p.kind == a.kind && p.output == a.output);
            if on.any(|p| p.moved_itself(b.p, a.p)) {
                return;
            }
        }
        if let (Some(s), Some(a), Some(b)) = (&mut self.search, &self.at, &was) {
            let there = a.kind == Kind::Launcher && b.kind == Kind::Launcher;
            if there && a.p != b.p && s.it.hover(a.p, &self.config) {
                s.used = Instant::now();
                self.dirty(Kind::Launcher);
            }
        }
        if let (Some(a), Some(b)) = (&self.at, &was) {
            let p = a.p;
            match a.kind {
                _ if a.kind != b.kind || p == b.p => (),
                Kind::Controls => self.controls_moved(p),
                Kind::Inbox => self.inbox_moved(p),
                Kind::Power => self.power_moved(p),
                Kind::List => self.list_moved(p),
                Kind::Canvas => self.map_moved(p),
                Kind::Shot => self.shot_moved(p),
                _ => (),
            }
        }
    }

    pub fn button(&mut self, button: u32, down: bool) {
        let (left, right, middle) = (button == 0x110, button == 0x111, button == 0x112);
        let Some(at) = self.at.clone() else { return };
        match at.kind {
            Kind::Bar if down && (left || right) => self.on_cell(&at, usize::from(right)),
            Kind::Outside if down => self.close_all(),
            Kind::List if down && (left || right || middle) => self.list_button(at.p, left, middle),
            Kind::Message if down => {
                if let Some(f) = self.message.take().and_then(|m| m.opens).filter(|_| left) {
                    self.spawn(&["xdg-open".into(), f.to_string_lossy().into()], None);
                }
            }
            Kind::Shot => self.shot_button(&at, left, down),
            Kind::Notes if down => self.notes_button(at.p, left),
            Kind::Power if down && left => self.power_button(at.p),
            Kind::Inbox if down => self.inbox_button(at.p, left, middle),
            Kind::Controls if left || right => self.controls_button(at.p, left, down),
            Kind::Launcher if down && left => {
                if let Some(then) = self.search.as_mut().map(|s| s.it.click(at.p, &self.config)) {
                    self.searched(then);
                }
            }
            Kind::Canvas if left || right => self.map_button(&at.output, at.p, left, down),
            _ => (),
        }
    }

    /// Down is more than 0.
    pub fn scroll(&mut self, by: f64) {
        let Some(at) = self.at.clone() else { return };
        match at.kind {
            Kind::Bar => {
                for _ in 0..steps(&mut self.scrolled, by) {
                    self.on_cell(&at, if by < 0.0 { 2 } else { 3 });
                }
            }
            Kind::Canvas => {
                let Some(m) = self.state.monitor(&at.output) else { return };
                let zoom = (f64::from(m.viewport.zoom) * 1.15f64.powf(-by / NOTCH)).clamp(0.05, 8.0);
                self.uwc.send(&format!("zoom {zoom}"));
            }
            Kind::Inbox => {
                let n = steps(&mut self.scrolled, by) as i32;
                if n > 0 {
                    self.inbox_scroll(if by < 0.0 { -n } else { n });
                }
            }
            Kind::List => {
                let n = steps(&mut self.scrolled, by) as i32;
                if n > 0 {
                    self.list_scroll(if by < 0.0 { -n } else { n });
                }
            }
            Kind::Calendar => {
                let n = steps(&mut self.scrolled, by) as i32;
                if n > 0 {
                    self.turn_page(Some(if by < 0.0 { -n } else { n }));
                }
            }
            Kind::Controls => {
                let n = steps(&mut self.scrolled, by) as i32;
                if n > 0 {
                    self.controls_scroll(at.p, if by < 0.0 { -n } else { n });
                }
            }
            Kind::Launcher => {
                let n = steps(&mut self.scrolled, by) as i32;
                if let Some(s) = self.search.as_mut().filter(|_| n > 0) {
                    s.used = Instant::now();
                    s.it.scroll(if by < 0.0 { -n } else { n }, self.config.launcher.lines);
                    self.dirty(Kind::Launcher);
                }
            }
            _ => (),
        }
    }

    fn cell_at(&self, at: &At) -> Option<&bar::Cell> {
        let (contents, _) = self.contents.get(&at.output)?;
        let width = self.panels.iter().find(|p| p.kind == Kind::Bar && p.output == at.output)?.size.0;
        contents.0.iter().find(|c| c.reach(self.shift(), width).has(at.p))
    }

    fn on_cell(&mut self, at: &At, which: usize) {
        if let Some((a, x)) = self.cell_at(at).and_then(|c| Some((c.does[which].clone()?, c.at.x))) {
            self.near = Some(x + self.shift());
            self.act(a, &at.output);
            self.near = None;
        }
    }

    pub fn key(&mut self, e: &KeyEvent) {
        if !self.questions.is_empty() {
            return self.password_key(e);
        }
        let (pressed, k) = (e.keysym, key(e.keysym, self.modifiers, false));
        if self.shot_open() {
            return self.shot_key(e, k);
        }
        if let Some(s) = &mut self.search {
            s.used = Instant::now();
            let then = s.it.key(e, self.modifiers, self.config.launcher.lines);
            return self.searched(then);
        }
        if self.controls.is_some() {
            return k.map_or((), |k| self.controls_key(k));
        }
        if self.notices.inbox.is_some() {
            return self.inbox_key(pressed);
        }
        if self.power.is_some() {
            return k.map_or((), |k| self.power_key(k));
        }
        if self.calendar.is_some() {
            return k.map_or((), |k| self.calendar_key(k));
        }
        if self.panels.iter().any(|p| p.kind == Kind::List) {
            return self.list_key(e);
        }
        if self.map.is_some() {
            self.map_key(e);
        }
    }

    // ---- after everything that happened --------------------------------------------------------

    fn output(&self, name: &str) -> Option<WlOutput> {
        self.outputs.outputs().find(|o| self.outputs.info(o).is_some_and(|i| i.name.as_deref() == Some(name)))
    }

    /// The bar is there whatever happens, and windows are beside it.
    fn always(&self) -> bool {
        !self.game.hides_bar && self.kept.unwrap_or(self.config.bar.show.always)
    }

    /// How far the bar's contents are to the right of where they belong.
    fn shift(&self) -> f32 {
        // (No further than there is room beside the text of what is at the edge.)
        let paddings = self.config.bar.items.values().filter_map(|i| i.look.padding);
        let most = paddings.fold(self.config.padding, f32::min).min(self.config.bar.shift) as u64;
        if !self.always() || most == 0 {
            return 0.0;
        }
        let now = jiff::Timestamp::now().as_second() as u64 / STEP;
        // Back and forth.
        let at = now % (4 * most);
        (if at <= 2 * most { at as f32 } else { (4 * most - at) as f32 }) - most as f32
    }

    /// The monitors that have a bar now.
    fn bars(&mut self, now: Instant, wake: &mut Wake) -> Vec<String> {
        let show = self.config.bar.show;
        if self.always() {
            return self.state.monitors.iter().map(|m| m.name.clone()).collect();
        }
        if let Some(at) = self.at.as_ref().filter(|a| a.kind == Kind::Bar) {
            return vec![at.output.clone()];
        }
        self.linger.take_if(|l| now >= l.1);
        if let Some((on, until)) = &self.linger {
            wake.at(*until);
            return vec![on.clone()];
        }
        let held = self.held.filter(|_| show.hold_mod).map(|since| since + self.config.bar.hold_delay);
        if let Some(from) = held.filter(|h| *h > now) {
            wake.at(from);
        }
        if held.is_some_and(|h| h <= now) {
            return vec![self.state.selmon.clone()];
        }
        Vec::new()
    }

    /// The panels there should be, and how they lie on the screen.
    fn wanted(&mut self, now: Instant, wake: &mut Wake) -> Vec<(Kind, String, Place)> {
        let top = if self.config.bar.bottom { Anchor::BOTTOM } else { Anchor::TOP };
        let line = top | Anchor::LEFT | Anchor::RIGHT;
        let place = |size, anchor, layer| Place { size, anchor, margin: 0, x: 0, zone: 0, layer, keyboard: false };
        let everywhere = Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT;
        let mut all = Vec::new();
        let show = self.config.bar.show;
        if show.edge && !self.always() {
            for m in &self.state.monitors {
                // (Over what others keep free, at the very edge.)
                all.push((Kind::Edge, m.name.clone(), Place { zone: -1, ..place((0, 1), line, Layer::Top) }));
            }
        }
        let height = self.config.bar.height;
        for name in self.bars(now, wake) {
            let zone = if self.always() { height as i32 } else { -1 };
            all.push((Kind::Bar, name, Place { zone, ..place((0, height as u32), line, Layer::Top) }));
        }
        let timeout = self.config.canvas.timeout;
        self.map.take_if(|m| now >= m.used + timeout || self.state.monitor(&m.output).is_none());
        if let Some(m) = &self.map {
            wake.at(m.used + timeout);
            let size = (self.config.canvas.width as u32, self.config.canvas.height as u32);
            let p = Place { keyboard: true, ..place(size, Anchor::empty(), Layer::Overlay) };
            all.push((Kind::Canvas, m.output.clone(), p));
        }
        let timeout = self.config.launcher.timeout;
        self.search.take_if(|s| now >= s.used + timeout || self.state.monitor(&s.output).is_none());
        if let Some(s) = &self.search {
            wake.at(s.used + timeout);
            let p = Place { keyboard: true, ..place(launcher::size(&self.config), Anchor::empty(), Layer::Overlay) };
            all.push((Kind::Launcher, s.output.clone(), p));
        }
        let timeout = self.config.controls.timeout;
        self.controls.take_if(|c| now >= c.used + timeout || self.state.monitor(&c.output).is_none());
        if let Some(c) = &self.controls {
            wake.at(c.used + timeout);
            let size = controls::size(self.rows().len(), &self.config);
            let p = Place { keyboard: true, ..place(size, Anchor::empty(), Layer::Overlay) };
            all.push((Kind::Controls, c.output.clone(), p));
        }
        self.notices.inbox.take_if(|c| now >= c.used + timeout || self.state.monitor(&c.output).is_none());
        if let Some(l) = self.listed() {
            let size = (self.config.notifications.width as u32, l.height as u32);
            let p = Place { keyboard: true, ..place(size, Anchor::empty(), Layer::Overlay) };
            if let Some(i) = &self.notices.inbox {
                wake.at(i.used + timeout);
                all.push((Kind::Inbox, i.output.clone(), p));
            }
        }
        if let Some((output, height, urgent)) = self.popups(now, wake) {
            let c = &self.config.notifications;
            let side = [Anchor::LEFT, Anchor::empty(), Anchor::RIGHT][(c.position.0 + 1) as usize];
            let anchor = side | if c.position.1 { Anchor::BOTTOM } else { Anchor::TOP };
            // Below a fullscreen game or film, unless it is urgent.
            let layer = if urgent { Layer::Overlay } else { Layer::Top };
            let p = Place { margin: 10, ..place((c.width as u32, height as u32), anchor, layer) };
            all.push((Kind::Notes, output, p));
        }
        let timeout = self.config.power.timeout;
        self.power.take_if(|m| now >= m.used + timeout || self.state.monitor(&m.output).is_none());
        if let Some(m) = &self.power {
            wake.at(m.used + timeout);
            let p =
                Place { keyboard: true, ..place(crate::power::size(&self.config), Anchor::empty(), Layer::Overlay) };
            all.push((Kind::Power, m.output.clone(), p));
        }
        if let Some((output, p)) = self.calendar_panel(now, wake) {
            all.push((Kind::Calendar, output, p));
        }
        if let Some((output, p)) = self.list_panel(now, wake) {
            all.push((Kind::List, output, p));
        }
        if all.iter().any(|w| w.2.keyboard) {
            // (First: what is made later is above it.)
            let p = || Place { zone: -1, ..place((0, 0), everywhere, Layer::Overlay) };
            let outside = self.state.monitors.iter().map(|m| (Kind::Outside, m.name.clone(), p()));
            all.splice(0..0, outside.collect::<Vec<_>>());
        }
        if let Some((output, size)) = self.password_size(now, wake) {
            let p = Place { keyboard: true, ..place(size, Anchor::empty(), Layer::Overlay) };
            all.push((Kind::Password, output, p));
        }
        if self.idle.dim {
            for m in &self.state.monitors {
                all.push((Kind::Dim, m.name.clone(), Place { zone: -1, ..place((0, 0), everywhere, Layer::Overlay) }));
            }
        }
        for name in self.shot_places(now, wake) {
            let p = Place { zone: -1, keyboard: true, ..place((0, 0), everywhere, Layer::Overlay) };
            all.push((Kind::Shot, name, p));
        }
        self.level.take_if(|l| now >= l.2);
        // (Not when the panel has it already.)
        if let Some((output, _, until)) = self.level.as_ref().filter(|_| self.controls.is_none()) {
            wake.at(*until);
            let size = controls::level_size(&self.config);
            let p = Place { margin: 80, ..place(size, Anchor::BOTTOM, Layer::Overlay) };
            all.push((Kind::Level, output.clone(), p));
        }
        self.message.take_if(|m| now >= m.until);
        if let Some(Message { text, until, .. }) = &self.message {
            wake.at(*until);
            let (size, pad) = (self.config.font_size, self.config.padding);
            let widest = self.state.monitor(&self.state.selmon).map_or(800.0, |m| m.width - 40.0);
            let w = (self.fonts.width(text, size, 1.0) + 2.0 * pad + 4.0).min(widest).max(1.0);
            let p =
                Place { margin: 40, ..place((w.ceil() as u32, (size * 1.4 + 2.0 * pad) as u32), top, Layer::Overlay) };
            all.push((Kind::Message, self.state.selmon.clone(), p));
        }
        all
    }

    /// The commands of `custom`: those in the bar, while it is there to see, and all of them once at the start.
    fn ask_customs(&mut self, now: Instant, wake: &mut Wake) {
        let seen = self.panels.iter().any(|p| p.kind == Kind::Bar);
        let bar = &self.config.bar;
        for name in bar.left.iter().chain(&bar.center).chain(&bar.right) {
            let Some(item) = bar.items.get(name) else { continue };
            // One of its own, or what is read about the computer: that has no command.
            let own = crate::stats::ITEMS.contains(&name.as_str()) && item.run.is_none();
            // (Those are not read before there is a bar to show them.)
            let Some(run) = item.run.clone().or_else(|| (own && seen).then(String::new)) else { continue };
            let c =
                self.custom.entry(name.clone()).or_insert_with(|| Custom { run: run.clone(), ..Default::default() });
            if c.busy {
                continue;
            }
            let due = match (c.asked, item.every) {
                (None, _) => now,
                (Some(asked), Some(every)) if seen => asked + every,
                _ => continue,
            };
            if due > now {
                wake.at(due);
                continue;
            }
            (c.asked, c.busy) = (Some(now), true);
            let (to, name, run) = (self.results.clone(), name.clone(), run.clone());
            std::thread::spawn(move || {
                if own {
                    let _ = to.send((name.clone(), crate::stats::text(&name)));
                    return;
                }
                let out = Command::new("sh").args(["-c", &run]).stdin(Stdio::null()).stderr(Stdio::null()).output();
                let text =
                    out.map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string());
                let _ = to.send((name, text.unwrap_or_default()));
            });
        }
    }

    /// Brings the screen up to date. Returns when it has to be looked at again if nothing happens until then.
    pub fn turn(&mut self, qh: &QueueHandle<Self>) -> Option<Duration> {
        let now = Instant::now();
        let mut wake = Wake(None);
        if let Some(t) = self.written.map(|w| w + Duration::from_millis(60)) {
            if t <= now {
                let _ = self.reload();
            } else {
                wake.at(t);
            }
        }
        if let Some(t) = self.whites_due {
            if t <= now {
                self.whites_due = None;
                self.whites.write();
            } else {
                wake.at(t);
            }
        }
        self.listen(now, &mut wake);
        self.turn_night(qh, &mut wake);
        self.turn_timers(now, &mut wake);
        self.turn_presets(now, &mut wake);
        self.turn_shots(now, &mut wake);
        self.turn_game();
        self.turn_idle();
        self.turn_clips(qh);
        self.turn_wallpaper(now, &mut wake);
        let night = self.night.on(&self.config.night) && !self.night.failed();
        if std::mem::replace(&mut self.night_on, night) != night {
            self.dirty(Kind::Controls);
        }
        let wanted = self.wanted(now, &mut wake);
        let is = |p: &Panel, w: &(Kind, String, Place)| p.kind == w.0 && p.output == w.1;
        self.panels.retain(|p| wanted.iter().any(|w| is(p, w)));
        for w in &wanted {
            if let Some(p) = self.panels.iter_mut().find(|p| is(p, w)) {
                p.put(&w.2);
            } else if let Some(on) = self.output(&w.1) {
                self.panels.push(Panel::new(&self.make, qh, w.0, &w.1, &on, &w.2));
            }
        }
        // The pointer cannot be on what is no longer there.
        self.at.take_if(|a| !self.panels.iter().any(|p| p.kind == a.kind && p.output == a.output));
        self.ask_customs(now, &mut wake);
        self.draw(qh, &mut wake);
        self.write_down();
        wake.0.map(|t| t.saturating_duration_since(Instant::now()))
    }

    fn draw(&mut self, qh: &QueueHandle<Self>, wake: &mut Wake) {
        self.draw_shots(qh);
        let shift = self.shift();
        let list = self.listed();
        let password = self.password_look();
        let listing = self.list_look();
        let month = self.calendar.as_ref().map(|c| c.month);
        let menu = self.power.as_ref().map_or(0, |m| m.at);
        let (rows, row) = (self.rows(), self.level_row());
        let chosen = self.controls.as_ref().map_or(0, |c| c.at(&rows));
        let now = Instant::now();
        let (timer, awake) = self.timers.texts(now, wake);
        let facts = Facts {
            media: self.media.players.first(),
            timer,
            awake,
            game: self.game.on,
            recording: self.record.text(now, wake),
            sharing: self.state.shared(|pid| self.record.makes(pid)),
            battery: self.battery,
            config: &self.config,
            state: &self.state,
            custom: &self.printed,
            broken: self.broken.is_some(),
            volume: self.volume(Side::Output),
            notes: (self.notices.notes.missed(&self.config.notifications), self.notices.notes.is_quiet()),
            tray: self.lists.items().collect(),
            network: self.lists.net.as_ref().map(crate::network::State::short).unwrap_or_default(),
            bluetooth: self.lists.blue.as_ref().map(crate::bluetooth::State::short).unwrap_or_default(),
        };
        let shown = self.notices.notes.showing(self.config.notifications.most);
        let chosen_note = self.chosen_note();
        let clock = &self.config.bar.items["clock"].format;
        for p in self.panels.iter_mut().filter(|p| p.configured && p.kind != Kind::Shot) {
            let monitor = self.state.monitor(&p.output);
            if let (Kind::Bar, Some(m)) = (p.kind, monitor) {
                let new = (facts.contents(m, p.size.0, p.scale, &mut self.fonts), shift);
                if self.contents.get(&p.output) != Some(&new) {
                    self.contents.insert(p.output.clone(), new);
                    p.dirty = true;
                }
                let ms = jiff::Timestamp::now().as_millisecond() as u64;
                let every = if bar::seconds(clock) { 1000 } else { 60_000 };
                wake.at(Instant::now() + Duration::from_millis(every - ms % every + 5));
            }
            if !p.dirty || p.waiting {
                continue;
            }
            let on = self.at.as_ref().filter(|a| a.kind == p.kind && a.output == p.output).map(|a| a.p);
            let (kind, output, size) = (p.kind, p.output.clone(), p.size);
            let all = Rect::new(0.0, 0.0, size.0, size.1);
            let notes = &self.notices.notes;
            let (config, state, accent) = (&self.config, &self.state, self.accent);
            let (contents, map, search, message) = (&self.contents, &self.map, &self.search, &self.message);
            p.draw(&mut self.pool, &mut self.fonts, qh, |paper| match (kind, monitor) {
                (Kind::Bar, _) => {
                    if let Some((c, _)) = contents.get(&output) {
                        bar::draw(paper, c, config, accent, all, shift, on);
                    }
                }
                (Kind::Canvas, Some(m)) => {
                    let look = map.as_ref().map(|it| it.look(state, m, config, size, on)).unwrap_or_default();
                    map::draw(paper, state, m, config, accent, size, &look);
                }
                (Kind::Launcher, _) => {
                    if let Some(s) = search {
                        s.it.draw(paper, config, accent, all);
                    }
                }
                (Kind::Controls, _) => controls::draw(paper, &rows, chosen, config, accent, all),
                (Kind::Level, _) => {
                    if let Some(r) = &row {
                        controls::draw_level(paper, r, config, accent, all);
                    }
                }
                (Kind::Notes, _) => crate::notes::draw_stack(paper, &shown, config, accent, on),
                (Kind::Inbox, _) => {
                    if let Some(l) = &list {
                        crate::notes::draw_list(paper, notes, l, chosen_note, config, accent, all, on);
                    }
                }
                (Kind::Power, _) => crate::power::draw(paper, menu, config, accent, all),
                (Kind::Calendar, _) => {
                    if let Some(month) = month {
                        crate::calendar::draw(paper, month, jiff::Zoned::now().date(), config, accent, all);
                    }
                }
                (Kind::List, _) => {
                    if let Some((v, at)) = &listing {
                        v.draw(paper, *at, config, accent, all);
                    }
                }
                (Kind::Password, _) => {
                    if let Some(l) = &password {
                        l.draw(paper, config, accent, all);
                    }
                }
                (Kind::Dim, _) => paper.fill(all, [0, 0, 0, (config.idle.dim_by * 255.0) as u8]),
                (Kind::Message, _) => {
                    let color = |c| config.colors.get(c, accent);
                    paper.fill(all, color(Color::Background));
                    paper.outline(all, config.border.max(1.0), color(Color::Urgent));
                    let r = Rect::new(config.padding, 0.0, size.0 - 2.0 * config.padding, size.1);
                    let text = message.as_ref().map_or("", |m| &m.text);
                    paper.text(text, r, config.font_size, color(Color::Text));
                }
                _ => (), // the edge is there, but not to see
            });
        }
    }
}

/// The first moment at which something changes by itself.
struct Wake(Option<Instant>);

impl Wake {
    fn at(&mut self, t: Instant) {
        self.0 = Some(self.0.map_or(t, |w| w.min(t)));
    }
}

/// For main.rs, which has the globals.
pub fn maker(compositor: CompositorState, layers: smithay_client_toolkit::shell::wlr_layer::LayerShell) -> Maker {
    Maker { compositor, layers, viewporter: None, fractional: None }
}

/// How many whole steps scrolling `by` makes with what was `left` of before; the other way starts anew.
fn steps(left: &mut f64, by: f64) -> u32 {
    *left = if *left * by < 0.0 { by } else { *left + by };
    // (A step that is a little short, from rounding, is one.)
    let n = ((left.abs() + 0.5) / NOTCH).floor();
    *left -= (n * NOTCH).copysign(by);
    n as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rule_is_for_the_screen_that_stands_still() {
        assert!(FROZEN.contains(&format!("namespace=\"{}\"", Kind::Shot.name())));
    }

    #[test]
    fn a_touchpad_scrolls_in_steps() {
        let mut left = 0.0;
        assert_eq!((steps(&mut left, 15.0), steps(&mut left, 30.0), left), (1, 2, 0.0));
        assert_eq!((0..30).map(|_| steps(&mut left, 1.0)).sum::<u32>(), 2);
        assert_eq!((steps(&mut left, 10.0), steps(&mut left, -10.0), steps(&mut left, -5.0)), (0, 0, 1));
    }
}

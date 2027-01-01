//! The lock screen: black, with a dim clock that is somewhere else every minute. Processes of their own, so that nothing
//! that goes wrong elsewhere in oblong can touch them:
//!
//! - `oblong lock` starts the next one, and ends when the screen is locked.
//! - `oblong lock --hold` starts the screen, and starts it again if it should crash. (uwc shows nothing meanwhile: it
//!   unlocks only when it is told to.)
//! - `oblong lock --screen` shows it, and asks PAM (pam.rs) about what is typed. Should the one that holds it die, it
//!   starts another one for that: `oblong lock --hold --again`.
//!
//! The login screen (greet.rs) is this one too.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::{channel, EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{delegate_noop, Connection, Dispatch, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface, SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shm::{slot::SlotPool, Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_session_lock, delegate_shm, registry_handlers,
};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{self, ExtIdleNotificationV1};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

use crate::config::{Color, Config, Rgba};
use crate::draw::{Fonts, Paper, Rect};
use crate::entry::{Entry, Look};
use crate::greet::Greet;
use crate::pam::{self, Said};
use crate::uwc::{News, Uwc};

/// What the screen says on its standard output when it is there.
const LOCKED: &str = "locked";
/// The screen has been there.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// How the screen ends when starting it again is no use: it is not locked, or uwc is gone.
const NO_USE: u8 = 3;

/// `oblong lock` (or `greet`) with these words after it.
fn again(file: Option<&Path>, what: &str, how: &str) -> Result<Command, String> {
    // (Its file may have been replaced since this one started, and then only the kernel still has it.)
    let me = std::env::current_exe().ok().filter(|f| f.exists());
    let mut c = Command::new(me.unwrap_or("/proc/self/exe".into()));
    if let Some(f) = file {
        c.arg("-c").arg(f);
    }
    c.args([what, how]);
    Ok(c)
}

/// Returns when the screen is locked. It may have been already.
pub fn start(file: Option<&Path>) -> Result<(), String> {
    pam::service()?;
    let mut c = again(file, "lock", "--hold")?;
    // (A group of its own: Ctrl+C in the terminal where this was typed does not reach it. And it holds on to nothing
    // of whoever asked: a script that reads what this prints would wait for the password.)
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let mut line = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = BufReader::new(out).read_line(&mut line);
    }
    if line.trim() == LOCKED {
        // (It ends when it is unlocked. Who is still here then takes note of it.)
        std::thread::spawn(move || child.wait());
        return Ok(());
    }
    let mut why = String::new();
    if let Some(e) = child.stderr.take() {
        let _ = BufReader::new(e).read_line(&mut why);
    }
    let why = why.trim().trim_start_matches("oblong: ");
    Err(if why.is_empty() { "the screen is not locked".into() } else { format!("the screen is not locked: {why}") })
}

/// (Nobody may be listening any more, for which `eprintln` would end this.)
fn complain(text: &str) {
    let _ = writeln!(std::io::stderr(), "oblong: {text}");
}

/// The file that whoever holds the lock screen holds on to.
fn note() -> Result<PathBuf, String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    let display = std::env::var("WAYLAND_DISPLAY").map_err(|_| "WAYLAND_DISPLAY is not set")?.replace('/', "_");
    Ok(PathBuf::from(dir).join(format!("oblong-lock-{display}")))
}

/// Starts the lock screen, and another one when it crashes. `later`: there is one already, whose holder is gone: that
/// one writes to the standard input of this when it is no longer needed.
pub fn hold(file: Option<&Path>, later: bool) -> Result<(), String> {
    // One at a time. The file says "locked" once the screen is there.
    let path = note()?;
    let wrong = |e: std::io::Error| format!("{}: {e}", path.display());
    let one = std::fs::File::options().write(true).create(true).truncate(false).open(&path).map_err(wrong)?;
    while rustix::fs::flock(&one, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_err() {
        if !later && std::fs::read_to_string(&path).is_ok_and(|s| s == LOCKED) {
            println!("{LOCKED}");
            return Ok(());
        }
        // (Should the other one not manage, it is this one's turn.)
        std::thread::sleep(Duration::from_millis(10));
    }
    one.set_len(0).map_err(wrong)?;
    if later {
        std::fs::write(&path, LOCKED).map_err(wrong)?;
        // (Its end of this closes with it.)
        if std::io::stdin().read(&mut [0]).is_ok_and(|n| n > 0) {
            let _ = one.set_len(0);
            return Ok(());
        }
        complain("the lock screen has crashed; another one comes");
        std::thread::sleep(Duration::from_millis(500));
    }
    let mut first = !later;
    loop {
        let mut c = again(file, "lock", "--screen")?;
        if !first {
            c.stdout(Stdio::null()).stderr(Stdio::null());
        }
        let mut child = c.stdin(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        // Nothing is written there: it closes when this dies, and so the screen hears of that.
        let _here = child.stdin.take();
        if std::mem::take(&mut first) {
            // Only the screen has it now: whoever waits for its word hears it too when it dies before that.
            let null = std::fs::File::open("/dev/null").map_err(|e| e.to_string())?;
            rustix::stdio::dup2_stdout(&null).map_err(|e| e.to_string())?;
        }
        let end = child.wait().map_err(|e| e.to_string())?;
        // (If it was no use, it has said why.)
        if end.success() || end.code() == Some(i32::from(NO_USE)) {
            let _ = one.set_len(0);
            return Ok(());
        }
        complain(&format!("the lock screen has crashed ({end}); another one comes"));
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The one that holds the screen, when it is one that the screen started itself.
struct Holder {
    /// The screen ends as it should: none is needed any more.
    over: bool,
    tell: Option<ChildStdin>,
}

static HOLDER: Mutex<Holder> = Mutex::new(Holder { over: false, tell: None });

/// For a thread of the screen: there is always somebody who starts another one if this one crashes.
fn stay_held(file: Option<&Path>) {
    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    loop {
        let mut child = {
            let Ok(mut h) = HOLDER.lock() else { return };
            if h.over {
                return;
            }
            let started = again(file, "lock", "--hold").and_then(|mut c| {
                c.arg("--again").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map_err(|e| e.to_string())
            });
            match started {
                Ok(mut c) => {
                    h.tell = c.stdin.take();
                    Some(c)
                }
                Err(e) => {
                    complain(&e);
                    None
                }
            }
        };
        if let Some(c) = &mut child {
            let _ = c.wait();
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The screen ends, and no other one has to come.
fn no_more() {
    if let Ok(mut h) = HOLDER.lock() {
        h.over = true;
        if let Some(to) = &mut h.tell {
            let _ = to.write_all(b".");
        }
    }
}

/// The login screen: until somebody has logged in, and then no more of this uwc. What it says goes to uwc's log.
pub fn greet(file: &Path) -> ExitCode {
    let end = loop {
        let end = again(Some(file), "greet", "--screen").and_then(|mut c| c.status().map_err(|e| e.to_string()));
        match end {
            Ok(e) if e.success() => break ExitCode::SUCCESS,
            Ok(e) if e.code() == Some(i32::from(NO_USE)) => break ExitCode::FAILURE,
            Ok(e) => complain(&format!("the login screen has crashed ({e}); another one comes")),
            Err(e) => {
                complain(&e);
                break ExitCode::FAILURE;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    if let Ok(mut u) = Uwc::connect() {
        u.send("quit");
        // (It closes the line when it has heard it.)
        let _ = u.socket.set_nonblocking(false);
        while u.read().is_ok() {}
    }
    end
}

/// How a monitor's surface is.
struct Face {
    output: wl_output::WlOutput,
    surface: SessionLockSurface,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    size: (u32, u32),
    scale: f32,
    dirty: bool,
    waiting: bool,
}

impl Drop for Face {
    fn drop(&mut self) {
        // (Before the surface itself.)
        if let Some(f) = self.fractional.take() {
            f.destroy();
        }
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
    }
}

/// Everything that shows, apart from where.
#[derive(Default)]
struct Words {
    clock: String,
    date: String,
    /// Who logs in and to what, and which keys choose that. None of it on a lock screen.
    greet: Option<([String; 2], [String; 2])>,
    entry: Look,
    /// Caps Lock, the keyboard layout.
    keys: String,
}

struct Screen {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    compositor: CompositorState,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    handle: LoopHandle<'static, Screen>,
    lock: SessionLock,
    faces: Vec<Face>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    modifiers: Modifiers,
    idler: Option<ExtIdleNotifierV1>,
    idle: Option<ExtIdleNotificationV1>,

    uwc: Option<Uwc>,
    accent: Rgba,
    layout: String,
    config: Config,
    fonts: Fonts,

    entry: Entry,
    greet: Option<Greet>,
    failed: channel::Sender<String>,
    /// The minute that the clock shows, and the one that says where it is.
    minute: i64,
    place: i64,
    say: channel::Sender<Said>,
    /// None: still busy. True: unlocked.
    end: Option<bool>,
}

pub fn screen(file: Option<&Path>, greet: bool) -> ExitCode {
    // No picture of the memory in a crash report, and no debugger from another program of this user.
    // SAFETY: only sets a flag of this process.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    // (Only one that was started by a holder has a pipe there.)
    let pipe =
        rustix::fs::fstat(std::io::stdin()).is_ok_and(|s| rustix::fs::FileType::from_raw_mode(s.st_mode).is_fifo());
    if pipe && !greet {
        let file = file.map(Path::to_path_buf);
        std::thread::spawn(move || stay_held(file.as_deref()));
    }
    let end = show(file, greet);
    if let Err(e) = &end {
        complain(&e.to_string());
    }
    let code = code(end.ok(), SHOWN.load(Relaxed));
    if code == 0 || code == NO_USE {
        no_more();
    }
    ExitCode::from(code)
}

/// How the screen ends. `unlocked` is None for a mistake: a reason to start another one if it was there already, since
/// uwc still shows nothing. (Is uwc itself gone, the next one is not there, and it ends.)
fn code(unlocked: Option<bool>, shown: bool) -> u8 {
    match unlocked {
        Some(true) => 0,
        None if shown => 1,
        _ => NO_USE,
    }
}

fn show(file: Option<&Path>, greet: bool) -> Result<bool, Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<Screen>(&connection)?;
    let qh = queue.handle();
    let mut events = EventLoop::<Screen>::try_new()?;
    let handle = events.handle();
    WaylandSource::new(connection.clone(), queue).insert(handle.clone())?;
    // (With a mistake in it: as if it were empty. This is no moment to be difficult.)
    let config = crate::config::read(file).or_else(|_| crate::config::under(file));
    let mut config = config.unwrap_or_default();
    crate::words::set(&config.language);
    let greet = greet.then(|| Greet::new(&config.greeter));
    if let (Some(g), Some(file)) = (&greet, file) {
        let shared = crate::config::under(Some(file)).unwrap_or_default();
        if let Some(looks) = g.looks(file, shared, &crate::looks::dir()) {
            config = looks;
        }
    }
    let mut fonts = Fonts::new();
    fonts.set(&config.font);
    let (say, said) = channel::channel();
    let (failed, fails) = channel::channel();
    let shm = Shm::bind(&globals, &qh)?;
    let mut s = Screen {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm)?,
        shm,
        compositor: CompositorState::bind(&globals, &qh)?,
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        fractional: globals.bind(&qh, 1..=1, ()).ok(),
        handle: handle.clone(),
        lock: SessionLockState::new(&globals, &qh).lock(&qh)?,
        faces: Vec::new(),
        keyboard: None,
        pointer: None,
        modifiers: Modifiers::default(),
        idler: globals.bind(&qh, 1..=2, ()).ok(),
        idle: None,
        uwc: Uwc::connect().ok(),
        accent: [0, 0x55, 0x77, 255],
        layout: String::new(),
        config,
        fonts,
        entry: Entry::new(),
        greet,
        failed,
        minute: 0,
        place: 0,
        say,
        end: None,
    };
    handle.insert_source(said, |event, (), s: &mut Screen| {
        if let channel::Event::Msg(said) = event {
            s.said(said);
        }
    })?;
    handle.insert_source(fails, |event, (), s: &mut Screen| {
        if let channel::Event::Msg(e) = event {
            s.said(Said::Wrong(e));
        }
    })?;
    if let Some(socket) = s.uwc.as_ref().and_then(|u| u.socket.try_clone().ok()) {
        handle.insert_source(Generic::new(socket, Interest::READ, Mode::Level), |_, _, s: &mut Screen| {
            // (It does without: Wayland says when uwc is gone.)
            let Some(Ok(news)) = s.uwc.as_mut().map(Uwc::read) else {
                s.uwc = None;
                return Ok(PostAction::Remove);
            };
            news.into_iter().for_each(|n| s.news(n));
            Ok(PostAction::Continue)
        })?;
    }
    loop {
        let wake = s.turn(&qh);
        if let Some(unlocked) = s.end {
            if unlocked {
                s.lock.unlock();
                // It has to be there before this ends: uwc would take it for a crash.
                connection.roundtrip()?;
            }
            return Ok(unlocked);
        }
        events.dispatch(wake, &mut s)?;
    }
}

impl Screen {
    fn dirty(&mut self) {
        self.faces.iter_mut().for_each(|f| f.dirty = true);
    }

    fn news(&mut self, n: News) {
        match n {
            News::Accent(c) => self.accent = c,
            News::Described(_) | News::Binds(_) | News::Button(_) | News::Mode(_) => return,
            News::State(s) => {
                let k = &s.keyboard_layout;
                let name = if k.count > 1 { k.name.clone() } else { String::new() };
                if name == self.layout {
                    return;
                }
                self.layout = name;
            }
        }
        self.dirty();
    }

    fn said(&mut self, s: Said) {
        if matches!(s, Said::Right) {
            self.end = Some(true);
        }
        self.entry.said(s);
        self.dirty();
    }

    fn key(&mut self, e: &KeyEvent) {
        self.dirty();
        if let Some(g) = self.greet.as_mut().filter(|_| !self.entry.busy()) {
            if g.key(e.keysym, &self.failed) {
                self.entry = Entry::new();
                return;
            }
        }
        let Some((typed, answers)) = self.entry.key(e, self.modifiers) else { return };
        if let Some(g) = &self.greet {
            return g.check(typed, self.say.clone(), answers);
        }
        let (service, user) = match pam::service().and_then(|s| Ok((s, pam::name_of(pam::me())?))) {
            Ok(both) => both,
            Err(e) => return self.said(Said::Wrong(e)),
        };
        let say = self.say.clone();
        std::thread::spawn(move || pam::check(service, &user, typed, &say, &answers));
    }

    fn face(&mut self, s: &wl_surface::WlSurface) -> Option<&mut Face> {
        self.faces.iter_mut().find(|f| f.surface.wl_surface() == s)
    }

    /// uwc blanks the monitors, and they come back with the next key; this makes sure of that.
    fn power(&mut self, on: bool) {
        if let Some(u) = &mut self.uwc {
            u.send(if on { "dpms on" } else { "dpms off" });
        }
    }

    /// Brings the screen up to date. Returns when it has to be looked at again.
    fn turn(&mut self, qh: &QueueHandle<Self>) -> Option<Duration> {
        let mut wake = Duration::from_secs(3600);
        let quiet = self.entry.quiet();
        let now = Instant::now();
        let (forgot, next) = self.entry.forget(now);
        if let Some(t) = next {
            wake = t - now;
        }
        if forgot {
            self.dirty();
        }
        let now = jiff::Timestamp::now().as_millisecond();
        if now.div_euclid(60_000) != self.minute {
            self.minute = now.div_euclid(60_000);
            // (It does not run away from who is typing.)
            if quiet {
                self.place = self.minute;
            }
            self.dirty();
        }
        wake = wake.min(Duration::from_millis((60_001 - now.rem_euclid(60_000)) as u64));
        if self.idle.is_none() {
            if let (Some(after), Some(i), Some(seat)) =
                (self.config.lock.screen_off, &self.idler, self.seats.seats().next())
            {
                let ms = after.as_millis() as u32;
                // (A film that plays on behind the lock screen does not count, if uwc can tell.)
                use smithay_client_toolkit::reexports::client::Proxy;
                self.idle = Some(match i.version() {
                    1 => i.get_idle_notification(ms, &seat, qh, ()),
                    _ => i.get_input_idle_notification(ms, &seat, qh, ()),
                });
            }
        }
        self.draw(qh);
        Some(wake)
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        if !self.faces.iter().any(|f| f.dirty && !f.waiting && f.size.0 > 0) {
            return;
        }
        let c = &self.config;
        let caps = self.modifiers.caps_lock.then_some(t!("Caps Lock is on"));
        let keys = [caps.unwrap_or(""), &self.layout];
        let words = Words {
            clock: crate::bar::time(&c.lock.clock).unwrap_or_default(),
            date: crate::bar::time(&c.lock.date).unwrap_or_default(),
            greet: self.greet.as_ref().map(|g| ([g.who().into(), g.session().into()], g.help())),
            entry: self.entry.look(),
            keys: keys.into_iter().filter(|k| !k.is_empty()).collect::<Vec<_>>().join("   "),
        };
        for f in self.faces.iter_mut().filter(|f| f.dirty && !f.waiting && f.size.0 > 0) {
            let px = |v: u32| ((v as f32 * f.scale).round() as i32).max(1);
            let (w, h) = (px(f.size.0), px(f.size.1));
            let Ok((buffer, memory)) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Xrgb8888) else { continue };
            let size = (f.size.0 as f32, f.size.1 as f32);
            draw(&mut Paper::new(memory, (w, h), f.scale, &mut self.fonts), size, &words, self.place, c, self.accent);
            let s = f.surface.wl_surface();
            match &f.viewport {
                Some(v) => v.set_destination(f.size.0 as i32, f.size.1 as i32),
                None => s.set_buffer_scale(f.scale as i32),
            }
            s.damage_buffer(0, 0, w, h);
            s.frame(qh, s.clone());
            if buffer.attach_to(s).is_ok() {
                s.commit();
                (f.dirty, f.waiting) = (false, true);
            }
        }
    }

    fn cover(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        if self.faces.iter().any(|f| f.output == output) {
            return;
        }
        let surface = self.compositor.create_surface(qh);
        // (Nothing shows through it.)
        if let Ok(all) = Region::new(&self.compositor) {
            all.add(0, 0, i32::MAX, i32::MAX);
            surface.set_opaque_region(Some(all.wl_region()));
        }
        let viewport = self.fractional.as_ref().and(self.viewporter.as_ref()).map(|v| v.get_viewport(&surface, qh, ()));
        let fractional = viewport
            .as_ref()
            .and(self.fractional.as_ref())
            .map(|f| f.get_fractional_scale(&surface, qh, surface.clone()));
        let surface = self.lock.create_lock_surface(surface, &output, qh);
        let (size, scale) = ((0, 0), 1.0);
        self.faces.push(Face { output, surface, viewport, fractional, size, scale, dirty: true, waiting: false });
    }
}

/// Where the block of text is in this minute: all over the screen in the long run, never twice in a row at one place.
fn corner(minute: i64, room: (f32, f32)) -> (f32, f32) {
    let part = |by: f64| ((minute as f64 * by).fract().abs() as f32).clamp(0.0, 1.0);
    // (Multiples of these two are spread evenly, and do not repeat.)
    ((room.0 * part(0.754_877_666)).round(), (room.1 * part(0.569_840_291)).round())
}

fn draw(p: &mut Paper, (w, h): (f32, f32), words: &Words, minute: i64, c: &Config, uwc: Rgba) {
    let color = |n| c.colors.get(n, uwc);
    p.fill(Rect::new(0.0, 0.0, w, h), color(Color::Background));
    let (font, big) = (c.font_size, c.lock.size);
    let line = (font * 1.6).round();
    let wide = (big * 4.0).max(font * 26.0).min(w * 0.9);
    let high = (big * 1.25 + if words.greet.is_some() { 9.0 } else { 4.0 } * line).round();
    let margin = (w.min(h) * 0.06).round();
    let (x, y) = corner(minute, ((w - wide - 2.0 * margin).max(0.0), (h - high - 2.0 * margin).max(0.0)));
    let (x, mut y) = (x + margin, y + margin);
    let mut row = |p: &mut Paper, text: &str, size: f32, high: f32, color: Rgba| {
        p.text(text, Rect::new(x, y, wide, high), size, color);
        y += high;
        y - high
    };
    row(p, &words.clock, big, (big * 1.25).round(), color(Color::Dim));
    row(p, &words.date, font, line, color(Color::Dim));
    let mut hint = "";
    if let Some(([who, session], _)) = &words.greet {
        row(p, "", font, line, color(Color::Dim));
        row(p, who, font, line, color(Color::Text));
        row(p, session, font, line, color(Color::Dim));
        hint = t!("password");
    }
    let at = row(p, "", font, 2.0 * line, color(Color::Text));
    words.entry.draw(p, Rect::new(x, at, wide, 2.0 * line), hint, c, uwc);
    row(p, &words.keys, font, line, color(Color::Dim));
    for help in words.greet.iter().flat_map(|g| &g.1) {
        row(p, help, font, line, color(Color::Dim));
    }
}

// ---- what Wayland says ---------------------------------------------------------------------------

impl SessionLockHandler for Screen {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        SHOWN.store(true, Relaxed);
        if self.greet.is_some() {
            return;
        }
        if let Err(e) = note().and_then(|n| std::fs::write(n, LOCKED).map_err(|e| e.to_string())) {
            complain(&e);
        }
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{LOCKED}").and_then(|()| out.flush());
    }

    /// uwc does not want it, or no longer.
    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        complain("another program has locked it");
        self.end = Some(false);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        c: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        if let Some(f) = self.face(surface.wl_surface()) {
            // (Also when it still waits for a frame: the size has to be right at once.)
            (f.size, f.dirty, f.waiting) = (c.new_size, true, false);
        }
    }
}

impl KeyboardHandler for Screen {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        self.key(&e);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {
    }
    // (oblong repeats keys itself.)
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        held: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        if std::mem::replace(&mut self.modifiers, held).caps_lock != held.caps_lock {
            self.dirty();
        }
    }
}

impl PointerHandler for Screen {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for e in events {
            if let PointerEventKind::Enter { serial } = e.kind {
                pointer.set_cursor(serial, None, 0, 0);
            }
        }
    }
}

impl SeatHandler for Screen {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
        }
        if c == Capability::Keyboard && self.keyboard.is_none() {
            let again = Box::new(|s: &mut Self, _: &wl_keyboard::WlKeyboard, e: KeyEvent| {
                if crate::keys::repeats(e.keysym) {
                    s.key(&e);
                }
            });
            let to = self.handle.clone();
            self.keyboard = self.seats.get_keyboard_with_repeat(qh, &seat, None, to, again).ok();
        }
    }

    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, c: Capability) {
        if let Some(p) = self.pointer.take_if(|_| c == Capability::Pointer) {
            p.release();
        }
        if let Some(k) = self.keyboard.take_if(|_| c == Capability::Keyboard) {
            k.release();
        }
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl CompositorHandler for Screen {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, scale: i32) {
        if let Some(f) = self.face(s).filter(|f| f.fractional.is_none()) {
            (f.scale, f.dirty) = (scale as f32, true);
        }
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, _: u32) {
        if let Some(f) = self.face(s) {
            f.waiting = false;
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for Screen {
    fn event(
        s: &mut Self,
        _: &WpFractionalScaleV1,
        e: wp_fractional_scale_v1::Event,
        on: &wl_surface::WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (wp_fractional_scale_v1::Event::PreferredScale { scale }, Some(f)) = (e, s.face(on)) {
            (f.scale, f.dirty) = (scale as f32 / 120.0, true);
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for Screen {
    fn event(
        s: &mut Self,
        _: &ExtIdleNotificationV1,
        e: ext_idle_notification_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            ext_idle_notification_v1::Event::Idled => s.power(false),
            ext_idle_notification_v1::Event::Resumed => s.power(true),
            _ => (),
        }
    }
}

impl OutputHandler for Screen {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.cover(qh, output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.faces.retain(|f| f.output != output);
    }
}

impl ShmHandler for Screen {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Screen {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_noop!(Screen: WpViewporter);
delegate_noop!(Screen: WpViewport);
delegate_noop!(Screen: WpFractionalScaleManagerV1);
delegate_noop!(Screen: ExtIdleNotifierV1);
delegate_compositor!(Screen);
delegate_keyboard!(Screen);
delegate_output!(Screen);
delegate_pointer!(Screen);
delegate_registry!(Screen);
delegate_seat!(Screen);
delegate_session_lock!(Screen);
delegate_shm!(Screen);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_goes_all_over_the_screen() {
        let from = 30_000_000;
        let (mut left, mut top) = (0, 0);
        for m in from..from + 1000 {
            let (a, b) = (corner(m, (1000.0, 500.0)), corner(m + 1, (1000.0, 500.0)));
            assert!((0.0..=1000.0).contains(&a.0) && (0.0..=500.0).contains(&a.1), "{a:?}");
            assert!((a.0 - b.0).abs() > 50.0 && (a.1 - b.1).abs() > 25.0, "{a:?} {b:?}");
            left += usize::from(a.0 < 500.0);
            top += usize::from(a.1 < 250.0);
        }
        assert!((450..550).contains(&left) && (450..550).contains(&top));
        assert_eq!(corner(from, (0.0, 0.0)), (0.0, 0.0));
    }

    #[test]
    fn another_one_comes_only_if_that_helps() {
        assert_eq!((code(Some(true), true), code(Some(false), true), code(Some(false), false)), (0, NO_USE, NO_USE));
        assert_eq!((code(None, false), code(None, true)), (NO_USE, 1));
    }

    #[test]
    fn it_fits_on_any_screen() {
        let (c, mut fonts) = (Config::default(), Fonts::new());
        let words = Words {
            clock: "12:34".into(),
            entry: Look { typed: 500, note: "wrong password".into(), bad: true, ..Look::default() },
            ..Words::default()
        };
        for (w, h) in [(1, 1), (90, 40), (800, 600)] {
            let mut px = vec![9; (w * h * 4) as usize];
            draw(&mut Paper::new(&mut px, (w, h), 1.0, &mut fonts), (w as f32, h as f32), &words, 7, &c, [0; 4]);
            assert!(px.iter().all(|p| *p != 9) || w > 90);
        }
    }
}

//! Screenshots: uwc gives a picture of every monitor, a part of it is chosen, and it is saved and copied.

use smithay_client_toolkit::reexports::client::protocol::wl_shm;
use smithay_client_toolkit::reexports::client::{delegate_noop, Connection, Dispatch, WEnum};
use smithay_client_toolkit::shm::slot::Buffer;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;

use super::*;
use crate::config::Screenshot;
use crate::marks::{self, Marks};
use crate::shot::{self, Choice, Picture};

/// What a picture is wanted of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Of {
    /// To be chosen.
    Part,
    Screen,
    Window,
}

/// What the part that is chosen is for.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum For {
    #[default]
    Picture,
    Recording,
    /// The text in it.
    Text,
    /// Not a part: what color one point of it has.
    Color,
    /// To draw on it first.
    Edit,
}

/// How long the choice stays without use: it covers everything.
const PATIENCE: Duration = Duration::from_secs(60);
/// And a picture that is drawn on.
const EDITING: Duration = Duration::from_secs(600);

/// A picture that uwc is making.
struct Frame {
    output: String,
    pool: SlotPool,
    buffer: Buffer,
    size: (usize, usize, usize),
}

struct Taken {
    output: String,
    bright: Picture,
    dark: Picture,
}

/// Where the choice is made.
struct Choosing {
    what: For,
    all: Vec<Taken>,
    used: Instant,
    /// The corner that the button went down at.
    from: Option<(f32, f32)>,
    /// (Its memory goes with it: several pictures of a whole screen.)
    pool: SlotPool,
}

/// Where one is drawn on.
struct Editing {
    of: Taken,
    marks: Marks,
    used: Instant,
    pool: SlotPool,
}

#[derive(Default)]
pub struct Shots {
    pub manager: Option<ZwlrScreencopyManagerV1>,
    /// To tell the shell how saving it went.
    pub done: Option<Sender<Done>>,
    pub read: Option<Sender<Result<String, String>>>,
    of: Option<(Of, For)>,
    /// To be made then.
    due: Option<(Instant, Of, For)>,
    waits: usize,
    frames: Vec<Frame>,
    got: Vec<(String, Picture)>,
    open: Option<Choosing>,
    editing: Option<Editing>,
}

/// The picture, as it is copied, and where it is, if it is saved. Or what went wrong.
pub type Done = (Option<Vec<u8>>, Result<Option<PathBuf>, String>);

impl Shell {
    /// Now, or after a while: to open a menu first.
    pub(super) fn shoot_in(&mut self, of: Of, edit: bool, after: Duration) -> Result<(), String> {
        let what = if edit { For::Edit } else { For::Picture };
        if after.is_zero() {
            return self.shoot(of, what);
        }
        self.shots.due = Some((Instant::now() + after, of, what));
        Ok(())
    }

    pub(super) fn turn_shots(&mut self, now: Instant, wake: &mut Wake) {
        if let Some((_, of, what)) = self.shots.due.take_if(|d| d.0 <= now) {
            if let Err(e) = self.shoot(of, what) {
                self.say(e);
            }
        }
        if let Some((at, ..)) = self.shots.due {
            wake.at(at);
        }
    }

    pub(super) fn shoot(&mut self, of: Of, what: For) -> Result<(), String> {
        // (What was drawn is not lost because of a key that was pressed again.)
        if self.shots.editing.is_some() || self.shots.open.take().is_some() || self.shots.waits > 0 {
            return Ok(());
        }
        let Some(manager) = &self.shots.manager else { return Err(t!("uwc gives no pictures of the screen").into()) };
        if of == Of::Window && !self.state.windows.iter().any(|w| w.focused) {
            return Err(t!("no window has the focus").into());
        }
        let only = (of == Of::Screen).then(|| self.state.selmon.clone());
        for m in self.state.monitors.iter().filter(|m| only.as_ref().is_none_or(|o| *o == m.name)) {
            if let Some(o) = self.output(&m.name) {
                // (0: without the pointer.)
                manager.capture_output(0, &o, &self.qh, m.name.clone());
                self.shots.waits += 1;
            }
        }
        self.shots.of = Some((of, what));
        Ok(())
    }

    /// One of the monitors is done, or failed.
    fn arrived(&mut self, picture: Option<(String, Picture)>) {
        self.shots.waits = self.shots.waits.saturating_sub(1);
        self.shots.got.extend(picture);
        if self.shots.waits > 0 {
            return;
        }
        let all = std::mem::take(&mut self.shots.got);
        self.shots.frames.clear();
        let Some((of, what)) = self.shots.of.take().filter(|_| !all.is_empty()) else {
            return self.say(t!("uwc gave no picture of the screen").into());
        };
        let size = |s: &Self, name: &str| s.state.monitor(name).map(|m| (m.width, m.height));
        match of {
            Of::Part => {
                let Ok(pool) = SlotPool::new(4096, &self.shm) else { return };
                let dark = |p: &Picture| if what == For::Color { p.clone() } else { p.dark() };
                let taken = |(output, bright): (String, Picture)| Taken { output, dark: dark(&bright), bright };
                let all = all.into_iter().map(taken).collect();
                self.shots.open = Some(Choosing { what, all, used: Instant::now(), from: None, pool });
            }
            Of::Screen => {
                let Some((output, p)) = all.into_iter().next() else { return };
                match size(self, &output) {
                    Some((w, h)) if what == For::Edit => self.edit(output, p, Rect::new(0.0, 0.0, w, h)),
                    _ => self.keep(p, what),
                }
            }
            Of::Window => {
                let Some(w) = self.state.windows.iter().find(|w| w.focused) else { return };
                let picture = all.iter().find(|p| p.0 == w.monitor).zip(size(self, &w.monitor));
                let Some(((_, p), size)) = picture else { return };
                let Some(r) = self.on_screen(w) else { return };
                let cut = p.cut(r, size);
                if cut.px.is_empty() {
                    return self.say(t!("{} is not on the screen", w.title));
                }
                if what == For::Edit {
                    let (on, p, all) = (w.monitor.clone(), p.clone(), Rect::new(0.0, 0.0, size.0, size.1));
                    return self.edit(on, p, r.cut(&all));
                }
                self.keep(cut, what);
            }
        }
    }

    /// Where a window is on its monitor.
    fn on_screen(&self, w: &crate::uwc::Window) -> Option<Rect> {
        let m = self.state.monitor(&w.monitor)?;
        let (r, v) = (map::window(w), m.viewport);
        Some(Rect::new((r.x - v.x) * v.zoom, (r.y - v.y) * v.zoom, r.w * v.zoom, r.h * v.zoom))
    }

    /// What a click or Enter would take on this monitor.
    fn choice(&self, output: &str) -> Option<Choice> {
        let at = self.at.as_ref().filter(|a| a.kind == Kind::Shot && a.output == output)?;
        let m = self.state.monitor(output)?;
        if let Some(from) = self.shots.open.as_ref()?.from {
            let part = shot::between(from, at.p);
            if part.w.max(part.h) > 3.0 {
                return Some(Choice { part, drawn: true });
            }
        }
        // (The last one is the highest.)
        let on = self.state.windows.iter().filter(|w| {
            let shows = w.pinned || w.tags & m.shown() != 0;
            w.monitor == output && shows && !w.minimized
        });
        let part = on.filter_map(|w| self.on_screen(w)).rfind(|r| r.has(at.p));
        Some(Choice { part: part.unwrap_or(Rect::new(0.0, 0.0, m.width, m.height)), drawn: false })
    }

    pub(super) fn shot_places(&mut self, now: Instant, wake: &mut Wake) -> Vec<String> {
        self.shots.open.take_if(|o| now >= o.used + PATIENCE);
        self.shots.editing.take_if(|e| now >= e.used + EDITING);
        if let Some(e) = &self.shots.editing {
            wake.at(e.used + EDITING);
            return vec![e.of.output.clone()];
        }
        let Some(o) = &self.shots.open else { return Vec::new() };
        wake.at(o.used + PATIENCE);
        // (The one with the pointer last: the last one has the keyboard.)
        let mut names: Vec<_> = o.all.iter().map(|t| t.output.clone()).collect();
        names.sort_by_key(|n| *n == self.state.selmon);
        names
    }

    pub(super) fn shot_open(&self) -> bool {
        self.shots.open.is_some() || self.shots.editing.is_some()
    }

    /// Nothing changes there when the pointer moves.
    pub(super) fn shot_rests(&self) -> bool {
        self.shots.editing.as_ref().is_some_and(|e| !e.marks.is_drawing())
    }

    pub(super) fn shot_moved(&mut self, to: (f32, f32)) {
        if let Some(e) = &mut self.shots.editing {
            e.marks.moved(to);
        }
    }

    /// Opens a picture of a monitor to draw on this part of it, in a program for that or here.
    fn edit(&mut self, output: String, bright: Picture, part: Rect) {
        self.shots.open = None;
        if let Some(words) = crate::drawer::command(&self.config, self.accent) {
            let size = self.state.monitor(&output).map(|m| (m.width, m.height));
            return size.map_or((), |size| self.hand_over(bright.cut(part, size), words));
        }
        let Ok(pool) = SlotPool::new(4096, &self.shm) else { return };
        let of = Taken { output, dark: bright.dark(), bright };
        self.shots.editing = Some(Editing { of, marks: Marks::new(part), used: Instant::now(), pool });
        self.dirty(Kind::Shot);
    }

    fn edited(&mut self, what: Option<marks::Do>) {
        self.dirty(Kind::Shot);
        let Some(e) = self.shots.editing.take_if(|_| what.is_some()) else { return };
        let all = self.state.monitor(&e.of.output).map(|m| (m.width, m.height));
        if let Some(all) = all.filter(|_| what == Some(marks::Do::Save)) {
            let p = e.marks.done(&e.of.bright, all, &mut self.fonts, &self.config, self.accent);
            self.keep(p, For::Picture);
        }
    }

    pub(super) fn shot_key(&mut self, e: &KeyEvent, key: Option<Key>) {
        if let Some(editing) = &mut self.shots.editing {
            editing.used = Instant::now();
            let what = editing.marks.key(e, self.modifiers);
            return self.edited(what);
        }
        if let Some(o) = self.shots.open.as_mut().filter(|_| e.keysym == Keysym::e) {
            o.what = match o.what {
                For::Picture => For::Edit,
                For::Edit => For::Picture,
                other => other,
            };
            return self.dirty(Kind::Shot);
        }
        let Some(key) = key else { return };
        match key {
            Key::Close => self.shots.open = None,
            Key::Choose => {
                let on = self.at.as_ref().filter(|a| a.kind == Kind::Shot).map_or(&self.state.selmon, |a| &a.output);
                let on = on.clone();
                let Some(o) = self.shots.open.take() else { return };
                let what = o.what;
                match what {
                    For::Picture | For::Text => {
                        if let Some(t) = o.all.into_iter().find(|t| t.output == on) {
                            self.keep(t.bright, what);
                        }
                    }
                    For::Edit => {
                        let all = self.state.monitor(&on).map(|m| Rect::new(0.0, 0.0, m.width, m.height));
                        let taken = o.all.into_iter().find(|t| t.output == on);
                        if let Some((all, t)) = all.zip(taken) {
                            self.edit(on, t.bright, all);
                        }
                    }
                    For::Recording => self.begin_recording(&on, None),
                    For::Color => self.pick(&o),
                }
            }
            _ => (),
        }
    }

    pub(super) fn shot_button(&mut self, at: &At, left: bool, down: bool) {
        if let Some(e) = &mut self.shots.editing {
            e.used = Instant::now();
            let what = match (left, down) {
                (true, true) => e.marks.press(at.p),
                (true, false) => {
                    e.marks.release(at.p);
                    None
                }
                _ => return,
            };
            return self.edited(what);
        }
        let Some(o) = &mut self.shots.open else { return };
        o.used = Instant::now();
        if !left {
            if down {
                self.shots.open = None;
            }
        } else if down {
            o.from = Some(at.p);
        } else if o.from.is_some() {
            let choice = self.choice(&at.output);
            let size = self.state.monitor(&at.output).map(|m| (m.width, m.height));
            let Some(o) = self.shots.open.take() else { return };
            let what = o.what;
            match what {
                For::Picture | For::Text | For::Edit => (),
                For::Recording => return self.begin_recording(&at.output, choice.map(|c| c.part)),
                For::Color => return self.pick(&o),
            }
            let picture = o.all.into_iter().find(|t| t.output == at.output);
            if let Some(((c, size), t)) = choice.zip(size).zip(picture) {
                if what == For::Edit {
                    return self.edit(t.output, t.bright, c.part.cut(&Rect::new(0.0, 0.0, size.0, size.1)));
                }
                self.keep(t.bright.cut(c.part, size), what);
            }
        }
        self.dirty(Kind::Shot);
    }

    fn begin_recording(&mut self, output: &str, part: Option<Rect>) {
        let all = self.state.monitor(output).map(|m| Rect::new(0.0, 0.0, m.width, m.height));
        // (Only what is on the screen, and all of it is no part.)
        let part = part.zip(all).map(|(p, all)| p.cut(&all)).filter(|p| Some(*p) != all);
        if let Err(e) = self.record(output, part) {
            self.say(e);
        }
    }

    /// The color under the pointer.
    fn color_at(&self, o: &Choosing) -> Option<Rgba> {
        let at = self.at.as_ref().filter(|a| a.kind == Kind::Shot)?;
        let m = self.state.monitor(&at.output)?;
        o.all.iter().find(|t| t.output == at.output)?.bright.color(at.p, (m.width, m.height))
    }

    fn pick(&mut self, o: &Choosing) {
        let Some([r, g, b, _]) = self.color_at(o) else { return };
        let text = format!("#{r:02x}{g:02x}{b:02x}");
        self.copy(vec![("text/plain;charset=utf-8".into(), text.clone().into_bytes())]);
        self.tell(t!("{} is copied", text), None);
    }

    pub(super) fn draw_shots(&mut self, qh: &QueueHandle<Self>) {
        for i in 0..self.panels.len() {
            let p = &self.panels[i];
            if p.kind != Kind::Shot || !p.configured || !p.dirty || p.waiting {
                continue;
            }
            let output = p.output.clone();
            let choice = self.choice(&output);
            let color = self.shots.open.as_ref().filter(|o| o.what == For::Color).map(|o| self.color_at(o));
            let on = self.at.as_ref().filter(|a| a.kind == Kind::Shot && a.output == output).map(|a| a.p);
            if let Some(e) = self.shots.editing.as_mut().filter(|e| e.of.output == output) {
                let p = &mut self.panels[i];
                p.scale = e.of.bright.w as f32 / p.size.0.max(1.0);
                let all = Rect::new(0.0, 0.0, p.size.0, p.size.1);
                let (config, accent, of) = (&self.config, self.accent, (&e.of.bright, &e.of.dark));
                p.draw(&mut e.pool, &mut self.fonts, qh, |paper| e.marks.draw(paper, of, config, accent, all));
                continue;
            }
            let Some(o) = &mut self.shots.open else { return };
            let edit = o.what == For::Edit;
            let Some(t) = o.all.iter().find(|t| t.output == output) else { continue };
            let p = &mut self.panels[i];
            // As sharp as it was, whatever the scale is said to be.
            p.scale = t.bright.w as f32 / p.size.0.max(1.0);
            let all = Rect::new(0.0, 0.0, p.size.0, p.size.1);
            let (config, accent) = (&self.config, self.accent);
            p.draw(&mut o.pool, &mut self.fonts, qh, |paper| match color {
                Some(color) => shot::draw_color(paper, &t.bright, color.zip(on), config, accent, all),
                None => shot::draw(paper, (&t.bright, &t.dark), choice, edit, config, accent, all),
            });
        }
    }

    /// Nothing is written or copied before it comes back: what is made unreadable on it was never anywhere.
    fn hand_over(&mut self, p: Picture, words: Vec<String>) {
        if p.px.is_empty() {
            return;
        }
        let (c, done) = (self.config.screenshot.clone(), self.shots.done.clone());
        std::thread::spawn(move || {
            let drawn = match crate::drawer::draw(&p, &words) {
                Ok(Some(png)) => finish(&c, png),
                Ok(None) => return,
                Err(e) => (None, Err(e)),
            };
            let _ = done.map(|d| d.send(drawn));
        });
    }

    /// Saves and copies it, as the config says; in a thread, because a large one takes a moment.
    fn keep(&mut self, p: Picture, what: For) {
        self.shots.open = None;
        if what == For::Text {
            return self.read_text(p);
        }
        let (c, done) = (self.config.screenshot.clone(), self.shots.done.clone());
        std::thread::spawn(move || {
            let png = match p.png() {
                Ok(png) if !p.px.is_empty() => png,
                Ok(_) => return,
                Err(e) => return drop(done.map(|d| d.send((None, Err(e))))),
            };
            let _ = done.map(|d| d.send(finish(&c, png)));
        });
    }

    /// (In a thread too: a whole screen takes seconds.)
    fn read_text(&mut self, p: Picture) {
        let (c, done) = (self.config.screenshot.clone(), self.shots.read.clone());
        if p.px.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            let text = crate::ocr::read(&p, &c.text_program, &c.text_language, crate::words::number_now());
            let _ = done.map(|d| d.send(text));
        });
    }

    pub fn text_read(&mut self, text: Result<String, String>) {
        match text {
            Err(e) => self.say(e),
            Ok(t) if t.is_empty() => self.tell(t!("there is no text in that").into(), None),
            Ok(t) => {
                let first = t.lines().next().unwrap_or_default();
                let short: String = first.chars().take(60).collect();
                let short = if short.len() < t.len() { short + "..." } else { short };
                self.copy(vec![("text/plain;charset=utf-8".into(), t.into_bytes())]);
                self.tell(t!("{} is copied", short), None);
            }
        }
    }

    pub fn shot_done(&mut self, (png, saved): Done) {
        let copied = png.is_some();
        if let Some(png) = png {
            self.copy(vec![("image/png".into(), png)]);
        }
        let text = match &saved {
            Err(e) => return self.say(t!("the screenshot is not saved: {}", e)),
            Ok(Some(f)) => {
                let name = f.file_name().unwrap_or_default().to_string_lossy();
                if copied {
                    t!("{}, and copied. Click to open it", name)
                } else {
                    t!("{}. Click to open it", name)
                }
            }
            Ok(None) if copied => t!("The screenshot is copied").into(),
            Ok(None) => return,
        };
        self.tell(text, saved.ok().flatten());
    }
}

fn finish(c: &Screenshot, png: Vec<u8>) -> Done {
    let saved = if c.save { save(&c.folder, t!("Screenshot"), "png", &png).map(Some) } else { Ok(None) };
    (c.copy.then_some(png), saved)
}

/// `$PICTURES` is the folder for pictures, `$VIDEOS` that for films, `$DOCUMENTS` that for documents, `~` is home.
pub(super) fn folder(name: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    let named = |variable: &str, or: &str| {
        let config = std::env::var("XDG_CONFIG_HOME").unwrap_or(format!("{home}/.config"));
        let dirs = std::fs::read_to_string(format!("{config}/user-dirs.dirs")).unwrap_or_default();
        let line = dirs.lines().find_map(|l| l.trim().strip_prefix(variable)).map(|v| v.trim_matches('"'));
        line.map_or(format!("{home}/{or}"), |l| l.replace("$HOME", &home))
    };
    let name = if name.contains("$PICTURES") {
        name.replace("$PICTURES", &named("XDG_PICTURES_DIR=", "Pictures"))
    } else if name.contains("$VIDEOS") {
        name.replace("$VIDEOS", &named("XDG_VIDEOS_DIR=", "Videos"))
    } else if name.contains("$DOCUMENTS") {
        name.replace("$DOCUMENTS", &named("XDG_DOCUMENTS_DIR=", "Documents"))
    } else {
        name.into()
    };
    name.strip_prefix("~/").map_or(PathBuf::from(&name), |rest| PathBuf::from(&home).join(rest))
}

/// A name with the time in it that nothing has yet.
pub(super) fn free(folder: &std::path::Path, what: &str, end: &str) -> PathBuf {
    let now = format!("{what} {}", jiff::Zoned::now().strftime("%Y-%m-%d %H.%M.%S"));
    // (Two in a second.)
    let names = std::iter::once(now.clone()).chain((2..).map(|i| format!("{now} {i}")));
    names.map(|n| folder.join(format!("{n}.{end}"))).find(|f| !f.exists()).expect("there is always a next one")
}

pub(super) fn save(to: &str, what: &str, end: &str, data: &[u8]) -> Result<PathBuf, String> {
    let folder = folder(to);
    let wrong = |e: std::io::Error| format!("{}: {e}", folder.display());
    std::fs::create_dir_all(&folder).map_err(wrong)?;
    let file = free(&folder, what, end);
    // (Under its own name when it is all there: other programs watch this folder.)
    let part = file.with_extension("part");
    std::fs::write(&part, data).and_then(|()| std::fs::rename(&part, &file)).map_err(wrong)?;
    Ok(file)
}

impl Dispatch<ZwlrScreencopyFrameV1, String> for Shell {
    fn event(
        s: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        e: zwlr_screencopy_frame_v1::Event,
        output: &String,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event as E;
        match e {
            E::Buffer { format: WEnum::Value(format), width, height, stride } => {
                let known = matches!(format, wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888);
                let made =
                    SlotPool::new((stride * height) as usize, &s.shm).ok().filter(|_| known).and_then(|mut p| {
                        let b = p.create_buffer(width as i32, height as i32, stride as i32, format).ok()?;
                        Some((b.0, p))
                    });
                let Some((buffer, pool)) = made else {
                    frame.destroy();
                    return s.arrived(None);
                };
                frame.copy(buffer.wl_buffer());
                let size = (width as usize, height as usize, stride as usize);
                s.shots.frames.push(Frame { output: output.clone(), pool, buffer, size });
            }
            E::Ready { .. } => {
                frame.destroy();
                let turned = s.output(output).and_then(|o| s.outputs.info(&o)).map(|i| i.transform);
                let f = s.shots.frames.iter_mut().find(|f| f.output == *output);
                let picture = f.and_then(|f| {
                    let (w, h, stride) = f.size;
                    Some(Picture::new(w, h, stride, f.buffer.canvas(&mut f.pool)?))
                });
                s.arrived(picture.zip(turned).map(|(p, t)| (output.clone(), p.upright(t))));
            }
            E::Failed => {
                frame.destroy();
                s.arrived(None);
            }
            _ => (),
        }
    }
}

delegate_noop!(Shell: ZwlrScreencopyManagerV1);

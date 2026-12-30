//! Screenshots: uwc gives a picture of every monitor, a part of it is chosen, and it is saved and copied.

use smithay_client_toolkit::reexports::client::protocol::wl_shm;
use smithay_client_toolkit::reexports::client::{delegate_noop, Connection, Dispatch, WEnum};
use smithay_client_toolkit::shm::slot::Buffer;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1};
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;

use super::*;
use crate::shot::{self, Choice, Picture};

/// What a picture is wanted of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Of {
    /// To be chosen.
    Part,
    Screen,
    Window,
}

/// How long the choice stays without use: it covers everything.
const PATIENCE: Duration = Duration::from_secs(60);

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
    all: Vec<Taken>,
    used: Instant,
    /// The corner that the button went down at.
    from: Option<(f32, f32)>,
    /// (Its memory goes with it: several pictures of a whole screen.)
    pool: SlotPool,
}

#[derive(Default)]
pub struct Shots {
    pub manager: Option<ZwlrScreencopyManagerV1>,
    /// To tell the shell how saving it went.
    pub done: Option<Sender<Done>>,
    of: Option<Of>,
    waits: usize,
    frames: Vec<Frame>,
    got: Vec<(String, Picture)>,
    open: Option<Choosing>,
}

/// The picture, as it is copied, and where it is, if it is saved. Or what went wrong.
pub type Done = (Option<Vec<u8>>, Result<Option<PathBuf>, String>);

impl Shell {
    pub(super) fn shoot(&mut self, of: Of) -> Result<(), String> {
        if self.shots.open.take().is_some() || self.shots.waits > 0 {
            return Ok(());
        }
        let Some(manager) = &self.shots.manager else { return Err("uwc gives no pictures of the screen".into()) };
        if of == Of::Window && !self.state.windows.iter().any(|w| w.focused) {
            return Err("no window has the focus".into());
        }
        let only = (of == Of::Screen).then(|| self.state.selmon.clone());
        for m in self.state.monitors.iter().filter(|m| only.as_ref().is_none_or(|o| *o == m.name)) {
            if let Some(o) = self.output(&m.name) {
                // (0: without the pointer.)
                manager.capture_output(0, &o, &self.qh, m.name.clone());
                self.shots.waits += 1;
            }
        }
        self.shots.of = Some(of);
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
        let Some(of) = self.shots.of.take().filter(|_| !all.is_empty()) else {
            return self.say("uwc gave no picture of the screen".into());
        };
        let size = |s: &Self, name: &str| s.state.monitor(name).map(|m| (m.width, m.height));
        match of {
            Of::Part => {
                let Ok(pool) = SlotPool::new(4096, &self.shm) else { return };
                let taken = |(output, bright): (String, Picture)| Taken { output, dark: bright.dark(), bright };
                let all = all.into_iter().map(taken).collect();
                self.shots.open = Some(Choosing { all, used: Instant::now(), from: None, pool });
            }
            Of::Screen => {
                let Some((_, p)) = all.into_iter().next() else { return };
                self.keep(p);
            }
            Of::Window => {
                let Some(w) = self.state.windows.iter().find(|w| w.focused) else { return };
                let picture = all.iter().find(|p| p.0 == w.monitor).zip(size(self, &w.monitor));
                let Some(((_, p), size)) = picture else { return };
                let Some(r) = self.on_screen(w) else { return };
                let cut = p.cut(r, size);
                if cut.px.is_empty() {
                    return self.say(format!("{} is not on the screen", w.title));
                }
                self.keep(cut);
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
        let Some(o) = &self.shots.open else { return Vec::new() };
        wake.at(o.used + PATIENCE);
        // (The one with the pointer last: the last one has the keyboard.)
        let mut names: Vec<_> = o.all.iter().map(|t| t.output.clone()).collect();
        names.sort_by_key(|n| *n == self.state.selmon);
        names
    }

    pub(super) fn shot_open(&self) -> bool {
        self.shots.open.is_some()
    }

    pub(super) fn shot_key(&mut self, key: Keysym) {
        match key {
            Keysym::Escape => self.shots.open = None,
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                let on = self.at.as_ref().filter(|a| a.kind == Kind::Shot).map_or(&self.state.selmon, |a| &a.output);
                let open = self.shots.open.take();
                let all = open.map(|o| o.all).unwrap_or_default();
                if let Some(t) = all.into_iter().find(|t| t.output == *on) {
                    self.keep(t.bright);
                }
            }
            _ => (),
        }
    }

    pub(super) fn shot_button(&mut self, at: &At, left: bool, down: bool) {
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
            let picture = o.all.iter().find(|t| t.output == at.output);
            if let Some(((c, size), t)) = choice.zip(size).zip(picture) {
                self.keep(t.bright.cut(c.part, size));
            }
        }
        self.dirty(Kind::Shot);
    }

    pub(super) fn draw_shots(&mut self, qh: &QueueHandle<Self>) {
        for i in 0..self.panels.len() {
            let p = &self.panels[i];
            if p.kind != Kind::Shot || !p.configured || !p.dirty || p.waiting {
                continue;
            }
            let output = p.output.clone();
            let choice = self.choice(&output);
            let Some(o) = &mut self.shots.open else { return };
            let Some(t) = o.all.iter().find(|t| t.output == output) else { continue };
            let p = &mut self.panels[i];
            // As sharp as it was, whatever the scale is said to be.
            p.scale = t.bright.w as f32 / p.size.0.max(1.0);
            let all = Rect::new(0.0, 0.0, p.size.0, p.size.1);
            let (config, accent) = (&self.config, self.accent);
            p.draw(&mut o.pool, &mut self.fonts, qh, |paper| {
                shot::draw(paper, (&t.bright, &t.dark), choice, config, accent, all);
            });
        }
    }

    /// Saves and copies it, as the config says; in a thread, because a large one takes a moment.
    fn keep(&mut self, p: Picture) {
        self.shots.open = None;
        let (c, done) = (self.config.screenshot.clone(), self.shots.done.clone());
        std::thread::spawn(move || {
            let png = match p.png() {
                Ok(png) if !p.px.is_empty() => png,
                Ok(_) => return,
                Err(e) => return drop(done.map(|d| d.send((None, Err(e))))),
            };
            let saved = if c.save { save(&c.folder, &png).map(Some) } else { Ok(None) };
            let _ = done.map(|d| d.send((c.copy.then_some(png), saved)));
        });
    }

    pub fn shot_done(&mut self, (png, saved): Done) {
        let copied = png.is_some();
        if let Some(png) = png {
            self.copy(vec![("image/png".into(), png)]);
        }
        let text = match &saved {
            Err(e) => return self.say(format!("the screenshot is not saved: {e}")),
            Ok(Some(f)) => {
                let name = f.file_name().unwrap_or_default().to_string_lossy();
                format!("{name}{}. Click to open it", if copied { ", and copied" } else { "" })
            }
            Ok(None) if copied => "The screenshot is copied".into(),
            Ok(None) => return,
        };
        self.tell(text, saved.ok().flatten());
    }
}

/// `$PICTURES` is the folder for pictures, `~` is home.
fn folder(name: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    let pictures = || {
        let config = std::env::var("XDG_CONFIG_HOME").unwrap_or(format!("{home}/.config"));
        let dirs = std::fs::read_to_string(format!("{config}/user-dirs.dirs")).unwrap_or_default();
        let line = dirs.lines().find_map(|l| l.trim().strip_prefix("XDG_PICTURES_DIR=")).map(|v| v.trim_matches('"'));
        line.map_or(format!("{home}/Pictures"), |l| l.replace("$HOME", &home))
    };
    let name = if name.contains("$PICTURES") { name.replace("$PICTURES", &pictures()) } else { name.into() };
    name.strip_prefix("~/").map_or(PathBuf::from(&name), |rest| PathBuf::from(&home).join(rest))
}

fn save(to: &str, png: &[u8]) -> Result<PathBuf, String> {
    let folder = folder(to);
    let wrong = |e: std::io::Error| format!("{}: {e}", folder.display());
    std::fs::create_dir_all(&folder).map_err(wrong)?;
    let now = jiff::Zoned::now().strftime("Screenshot %Y-%m-%d %H.%M.%S").to_string();
    // (Two in a second.)
    let names = std::iter::once(now.clone()).chain((2..).map(|i| format!("{now} {i}")));
    let file = names.map(|n| folder.join(n + ".png")).find(|f| !f.exists()).expect("there is always a next one");
    // (Under its own name when it is all there: other programs watch this folder.)
    let part = file.with_extension("part");
    std::fs::write(&part, png).and_then(|()| std::fs::rename(&part, &file)).map_err(wrong)?;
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

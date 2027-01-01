//! The Wayland part of the settings window.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{
    wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
};
use smithay_client_toolkit::reexports::client::{delegate_noop, Connection, Dispatch, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers, RawModifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler, BTN_LEFT};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowDecorations, WindowHandler};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::{slot::SlotPool, Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm, delegate_xdg_shell, delegate_xdg_window, registry_handlers,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1 as Inhibit,
    zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1 as Inhibitor,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

use super::Settings;
use crate::draw::{Fonts, Paper};
use crate::uwc::Uwc;
use xkbcommon::xkb;

const ID: &str = "oblong-settings";

struct App {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    handle: LoopHandle<'static, App>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    held: Modifiers,
    /// What is on the keys, and which layout is in use.
    keymap: Option<xkb::Keymap>,
    layout: u32,
    seat: Option<wl_seat::WlSeat>,
    /// While somebody presses a key for a bind: uwc leaves all of them to us.
    inhibit: Option<Inhibit>,
    inhibitor: Option<Inhibitor>,

    window: Window,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    size: (f32, f32),
    scale: f32,
    configured: bool,
    dirty: bool,
    waiting: bool,
    /// What was scrolled of a row.
    scrolled: f64,

    fonts: Fonts,
    settings: Settings,
}

/// `open`: the beginning of a page's name, or what to search.
pub fn run(file: Option<PathBuf>, open: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut uwc = Uwc::connect().map_err(|e| format!("cannot reach uwc: {e}. oblong is for uwc only"))?;
    if let Some(w) = crate::uwc::now()?.windows.iter().find(|w| w.app_id == ID) {
        // (One is enough.)
        uwc.send(&format!("focus {}", w.id));
        return Ok(());
    }
    let connection = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<App>(&connection)?;
    let qh = queue.handle();
    let mut events = EventLoop::<App>::try_new()?;
    let handle = events.handle();
    WaylandSource::new(connection, queue).insert(handle.clone())?;

    let compositor = CompositorState::bind(&globals, &qh)?;
    let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
    let scales: Option<WpFractionalScaleManagerV1> = globals.bind(&qh, 1..=1, ()).ok();
    let surface = compositor.create_surface(&qh);
    let viewport = scales.as_ref().and(viewporter.as_ref()).map(|v| v.get_viewport(&surface, &qh, ()));
    let fractional =
        viewport.as_ref().and(scales.as_ref()).map(|f| f.get_fractional_scale(&surface, &qh, surface.clone()));
    let window = XdgShell::bind(&globals, &qh)?.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Settings");
    window.set_app_id(ID);
    window.set_min_size(Some((560, 360)));
    window.commit();

    let shm = Shm::bind(&globals, &qh)?;
    let socket = Generic::new(uwc.socket.try_clone()?, Interest::READ, Mode::Level);
    let mut app = App {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm)?,
        shm,
        handle: handle.clone(),
        keyboard: None,
        pointer: None,
        held: Modifiers::default(),
        keymap: None,
        layout: 0,
        seat: None,
        inhibit: globals.bind(&qh, 1..=1, ()).ok(),
        inhibitor: None,
        window,
        viewport,
        fractional,
        size: (900.0, 620.0),
        scale: 1.0,
        configured: false,
        dirty: true,
        waiting: false,
        scrolled: 0.0,
        fonts: Fonts::new(),
        settings: Settings::new(uwc, file.clone(), open),
    };
    handle.insert_source(socket, |_, _, a: &mut App| {
        match a.settings.uwc.read() {
            Ok(news) => news.into_iter().for_each(|n| a.dirty |= a.settings.news(n)),
            Err(_) => a.settings.quit = true,
        }
        Ok(PostAction::Continue)
    })?;
    // (uwc says itself when its config was read again.)
    if let Some((fd, mut watch)) = file.and_then(crate::watch::new) {
        handle.insert_source(Generic::new(fd, Interest::READ, Mode::Level), move |_, fd, a: &mut App| {
            if watch.changed(fd) {
                a.settings.refresh();
                a.dirty = true;
            }
            Ok(PostAction::Continue)
        })?;
    }

    while !app.settings.quit {
        let now = Instant::now();
        let next = app.settings.tick(now);
        app.dirty |= next.is_some();
        app.all_keys(&qh);
        app.settings.pick();
        app.draw(&qh);
        events.dispatch(next.map(|n| n.saturating_duration_since(now).max(Duration::from_millis(1))), &mut app)?;
    }
    app.settings.close();
    Ok(())
}

impl App {
    fn draw(&mut self, qh: &QueueHandle<Self>) {
        if !self.dirty || self.waiting || !self.configured {
            return;
        }
        self.fonts.set(&self.settings.config.font);
        let px = |v: f32| (v * self.scale).round().max(1.0) as i32;
        let (w, h) = (px(self.size.0), px(self.size.1));
        let Ok((buffer, memory)) = self.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888) else { return };
        self.settings.draw(&mut Paper::new(memory, (w, h), self.scale, &mut self.fonts), self.size);
        let surface = self.window.wl_surface();
        match &self.viewport {
            Some(v) => v.set_destination(self.size.0 as i32, self.size.1 as i32),
            None => surface.set_buffer_scale(self.scale as i32),
        }
        surface.damage_buffer(0, 0, w, h);
        surface.frame(qh, surface.clone());
        if buffer.attach_to(surface).is_ok() {
            surface.commit();
            (self.dirty, self.waiting) = (false, true);
        }
    }

    fn all_keys(&mut self, qh: &QueueHandle<Self>) {
        match (self.settings.wants_all_keys(), &self.inhibitor) {
            (true, None) => {
                let all = self.inhibit.as_ref().zip(self.seat.as_ref());
                self.inhibitor = all.map(|(i, seat)| i.inhibit_shortcuts(self.window.wl_surface(), seat, qh, ()));
            }
            (false, Some(i)) => {
                i.destroy();
                self.inhibitor = None;
            }
            _ => (),
        }
    }

    fn key(&mut self, e: &KeyEvent) {
        if self.settings.wants_all_keys() {
            let code = xkb::Keycode::new(e.raw_code + 8);
            let on_it = self.keymap.as_ref().and_then(|k| {
                let layout = if self.layout < k.num_layouts_for_key(code) { self.layout } else { 0 };
                k.key_get_syms_by_level(code, layout, 0).first().copied()
            });
            self.settings.caught(on_it.unwrap_or(e.keysym), e.keysym, self.held);
        } else {
            self.settings.key(e, self.held);
        }
        self.settings.follow(self.size);
        self.dirty = true;
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.settings.quit = true;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        if let (Some(w), Some(h)) = c.new_size {
            self.size = (w.get() as f32, h.get() as f32);
        }
        (self.configured, self.dirty, self.waiting) = (true, true, false);
        self.settings.follow(self.size);
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for e in events {
            let at = (e.position.0 as f32, e.position.1 as f32);
            match e.kind {
                PointerEventKind::Press { button: BTN_LEFT, .. } => self.settings.click(at, self.size),
                PointerEventKind::Axis { vertical, .. } => {
                    // (A step of a wheel is 15 px: three rows.)
                    self.scrolled += vertical.absolute / 5.0;
                    let rows = self.scrolled.trunc();
                    self.scrolled -= rows;
                    self.settings.scroll(rows as i32, self.size);
                }
                _ => continue,
            }
            self.dirty = true;
        }
    }
}

impl KeyboardHandler for App {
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
        if self.settings.wants_all_keys() {
            self.settings.go(self.settings.at);
            self.dirty = true;
        }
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
        layout: u32,
    ) {
        (self.held, self.layout) = (held, layout);
    }
    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        keymap: Keymap<'_>,
    ) {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        self.keymap = xkb::Keymap::new_from_string(
            &context,
            keymap.as_string(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, scale: i32) {
        if self.fractional.is_none() {
            (self.scale, self.dirty) = (scale as f32, true);
        }
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.waiting = false;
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

impl Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for App {
    fn event(
        a: &mut Self,
        _: &WpFractionalScaleV1,
        e: wp_fractional_scale_v1::Event,
        _: &wl_surface::WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = e {
            (a.scale, a.dirty) = (scale as f32 / 120.0, true);
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
        }
        if c == Capability::Keyboard && self.keyboard.is_none() {
            self.seat = Some(seat.clone());
            let again = Box::new(|a: &mut Self, _: &wl_keyboard::WlKeyboard, e: KeyEvent| {
                // (Where a value is typed these two are for the text.)
                let text = matches!(e.keysym, Keysym::Delete | Keysym::space) && a.settings.in_field();
                if (text || crate::keys::repeats(e.keysym)) && !a.settings.wants_all_keys() {
                    a.key(&e);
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

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_noop!(App: WpViewporter);
delegate_noop!(App: Inhibit);
delegate_noop!(App: ignore Inhibitor);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_compositor!(App);
delegate_keyboard!(App);
delegate_output!(App);
delegate_pointer!(App);
delegate_registry!(App);
delegate_seat!(App);
delegate_shm!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);

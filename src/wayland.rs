//! The connection to uwc as a Wayland client, and the event loop.

use std::path::PathBuf;
use std::time::Instant;

use smithay_client_toolkit::activation::ActivationState;
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::{channel, EventLoop, Interest, LoopHandle, Mode, PostAction};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::registry_queue_init;
use smithay_client_toolkit::reexports::client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface};
use smithay_client_toolkit::reexports::client::{delegate_noop, Connection, Dispatch, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::{slot::SlotPool, Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_activation, delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, registry_handlers,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

use crate::panel::Panel;
use crate::shell::{maker, At, Parts, Shell};

/// What a thread of oblong's sends goes to the shell.
fn hear<T: 'static>(
    handle: &LoopHandle<'static, Shell>,
    then: impl Fn(&mut Shell, T) + 'static,
) -> Result<channel::Sender<T>, Box<dyn std::error::Error>> {
    let (to_shell, heard) = channel::channel();
    let source = move |event, (): &mut (), s: &mut Shell| {
        if let channel::Event::Msg(e) = event {
            then(s, e);
        }
    };
    handle.insert_source(heard, source).map_err(|e| e.to_string())?;
    Ok(to_shell)
}

pub fn run(file: Option<PathBuf>) -> Result<(), Box<dyn std::error::Error>> {
    let uwc = crate::uwc::Uwc::connect().map_err(|e| format!("cannot reach uwc: {e}. oblong is for uwc only"))?;
    let listener = crate::ipc::listen()?;
    let connection = Connection::connect_to_env()?;
    let (globals, queue) = registry_queue_init::<Shell>(&connection)?;
    let qh = queue.handle();
    let mut events = EventLoop::<Shell>::try_new()?;
    let handle = events.handle();
    WaylandSource::new(connection, queue).insert(handle.clone())?;

    let mut make = maker(CompositorState::bind(&globals, &qh)?, LayerShell::bind(&globals, &qh)?);
    make.viewporter = globals.bind(&qh, 1..=1, ()).ok();
    make.fractional = globals.bind(&qh, 1..=1, ()).ok();
    let activation = ActivationState::bind(&globals, &qh).ok();
    let notifier = globals.bind(&qh, 1..=1, ()).ok();
    let gamma = globals.bind(&qh, 1..=1, ()).ok();
    let shm = Shm::bind(&globals, &qh)?;
    let parts = Parts {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        pool: SlotPool::new(4096, &shm)?,
        shm,
        make,
    };
    let socket = Generic::new(uwc.socket.try_clone()?, Interest::READ, Mode::Level);
    let results = hear(&handle, |s, (name, text): (String, _)| s.printed(&name, text))?;
    let lights = crate::light::start(hear(&handle, Shell::found)?);
    let mut shell = Shell::new(parts, handle.clone(), qh.clone(), uwc, file.clone(), results, lights);
    shell.night.manager = gamma;
    shell.activation = activation;
    shell.clips.manager = globals.bind(&qh, 1..=1, ()).ok();
    shell.clips.load(crate::apps::dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("oblong/pinned")));
    shell.clips.arrived = Some(hear(&handle, Shell::copied)?);
    shell.wallpapers.arrived = Some(hear(&handle, Shell::small_wallpaper)?);
    shell.lists.tasks.to = Some(hear(&handle, Shell::tasks_are)?);
    shell.shots.manager = globals.bind(&qh, 1..=2, ()).ok();
    shell.shots.done = Some(hear(&handle, Shell::shot_done)?);
    shell.shots.read = Some(hear(&handle, Shell::text_read)?);
    crate::bus::start(hear(&handle, Shell::said)?);
    crate::polkit::start(hear(&handle, Shell::polkit)?);
    shell.checks = Some(hear(&handle, |s, (cookie, said): (String, _)| s.checked(&cookie, said))?);
    shell.lists.tray = Some(crate::tray::start(hear(&handle, Shell::tray)?));
    shell.lists.network = Some(crate::network::start(hear(&handle, Shell::network)?));
    shell.lists.bluetooth = Some(crate::bluetooth::start(hear(&handle, Shell::bluetooth)?));
    shell.record.done = Some(hear(&handle, Shell::recorded)?);
    shell.media.it = Some(crate::media::start(hear(&handle, Shell::plays)?));
    shell.profiles.it = Some(crate::profiles::start(hear(&handle, Shell::profile)?));
    crate::battery::start(hear(&handle, Shell::powered)?);
    let failed = hear(&handle, Shell::say)?;
    shell.go_on();
    shell.read_reminders();
    shell.idle.notifier = notifier;
    shell.idle.failed = Some(failed.clone());
    crate::session::start(file.clone(), shell.idle.before_sleep.clone(), failed);

    handle.insert_source(socket, |_, _, s: &mut Shell| {
        match s.uwc.read() {
            Ok(news) => news.into_iter().for_each(|n| s.news(n)),
            Err(_) => s.quit = true, // uwc has ended
        }
        Ok(PostAction::Continue)
    })?;
    handle.insert_source(Generic::new(listener, Interest::READ, Mode::Level), |_, listener, s: &mut Shell| {
        while let Ok((from, _)) = listener.accept() {
            s.asked(from);
        }
        Ok(PostAction::Continue)
    })?;
    if let Some((fd, mut watch)) = file.and_then(crate::watch::new) {
        handle.insert_source(Generic::new(fd, Interest::READ, Mode::Level), move |_, fd, s: &mut Shell| {
            if watch.changed(fd) {
                s.written = Some(Instant::now());
            }
            Ok(PostAction::Continue)
        })?;
    }

    while !shell.quit {
        let wake = shell.turn(&qh);
        if let Err(e) = events.dispatch(wake, &mut shell) {
            crate::ipc::close();
            return Err(e.into());
        }
    }
    crate::ipc::close();
    Ok(())
}

impl Shell {
    fn panel(&mut self, s: &wl_surface::WlSurface) -> Option<&mut Panel> {
        self.panels.iter_mut().find(|p| p.is(s))
    }
}

impl PointerHandler for Shell {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for e in events {
            match e.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    let p = (e.position.0 as f32, e.position.1 as f32);
                    let at = self.panel(&e.surface).map(|q| At { kind: q.kind, output: q.output.clone(), p });
                    self.moved(at);
                }
                PointerEventKind::Leave { .. } => self.moved(None),
                PointerEventKind::Press { button, serial, .. } => {
                    self.serial = Some(serial);
                    self.button(button, true);
                }
                PointerEventKind::Release { button, .. } => self.button(button, false),
                PointerEventKind::Axis { vertical, .. } if vertical.absolute != 0.0 => self.scroll(vertical.absolute),
                PointerEventKind::Axis { .. } => (),
            }
        }
    }
}

impl KeyboardHandler for Shell {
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
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        serial: u32,
        e: KeyEvent,
    ) {
        self.serial = Some(serial);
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
        self.modifiers = held;
    }
}

impl CompositorHandler for Shell {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, scale: i32) {
        if let Some(p) = self.panel(s).filter(|p| !p.exact()) {
            (p.scale, p.dirty) = (scale as f32, true);
        }
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, _: u32) {
        if let Some(p) = self.panel(s) {
            p.waiting = false;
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

impl Dispatch<WpFractionalScaleV1, wl_surface::WlSurface> for Shell {
    fn event(
        s: &mut Self,
        _: &WpFractionalScaleV1,
        e: wp_fractional_scale_v1::Event,
        on: &wl_surface::WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (wp_fractional_scale_v1::Event::PreferredScale { scale }, Some(p)) = (e, s.panel(on)) {
            (p.scale, p.dirty) = (scale as f32 / 120.0, true);
        }
    }
}

impl LayerShellHandler for Shell {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        // (Its monitor is gone. `turn` makes another one if it should still be there.)
        self.panels.retain(|p| p.layer != *layer);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        c: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(p) = self.panel(layer.wl_surface()) {
            p.sized(c.new_size.0, c.new_size.1);
            (p.configured, p.dirty, p.waiting) = (true, true, false);
        }
    }
}

impl SeatHandler for Shell {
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
            self.moved(None);
        }
        if let Some(k) = self.keyboard.take_if(|_| c == Capability::Keyboard) {
            k.release();
        }
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl OutputHandler for Shell {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for Shell {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Shell {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_noop!(Shell: WpViewporter);
delegate_noop!(Shell: WpViewport);
delegate_noop!(Shell: WpFractionalScaleManagerV1);
delegate_activation!(Shell, crate::shell::Ticket);
delegate_compositor!(Shell);
delegate_keyboard!(Shell);
delegate_layer!(Shell);
delegate_output!(Shell);
delegate_pointer!(Shell);
delegate_registry!(Shell);
delegate_seat!(Shell);
delegate_shm!(Shell);

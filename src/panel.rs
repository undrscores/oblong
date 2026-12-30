//! A rectangle on the screen: a layer surface, and when it has to be drawn.

use smithay_client_toolkit::compositor::{CompositorState, Region};
use smithay_client_toolkit::reexports::client::protocol::{wl_output::WlOutput, wl_shm, wl_surface::WlSurface};
use smithay_client_toolkit::reexports::client::QueueHandle;
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::slot::SlotPool;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

use crate::draw::{Fonts, Paper};
use crate::shell::Shell;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Bar,
    /// The line of px at the edge of the screen that brings the bar.
    Edge,
    Canvas,
    Launcher,
    Controls,
    Level,
    /// The new notifications, and the list of all.
    Notes,
    Inbox,
    Power,
    Calendar,
    List,
    /// The screen as it was, to choose a part of.
    Shot,
    /// Over all of the screen while a panel has the keyboard: a click beside it closes it.
    Outside,
    /// A program needs more rights.
    Password,
    /// Over everything, before the screen is locked.
    Dim,
    Message,
}

/// What makes surfaces.
pub struct Maker {
    pub compositor: CompositorState,
    pub layers: LayerShell,
    pub viewporter: Option<WpViewporter>,
    pub fractional: Option<WpFractionalScaleManagerV1>,
}

/// How a panel lies on the screen.
pub struct Place {
    /// 0 is as wide as the screen.
    pub size: (u32, u32),
    pub anchor: Anchor,
    pub margin: i32,
    /// From the left, when it is anchored there.
    pub x: i32,
    pub zone: i32,
    pub layer: Layer,
    pub keyboard: bool,
}

pub struct Panel {
    pub kind: Kind,
    /// The name of its monitor.
    pub output: String,
    pub layer: LayerSurface,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    /// As it was asked for; `size` is what uwc made of it.
    zone: i32,
    asked: (u32, u32),
    on: Layer,
    pub left: i32,
    pub size: (f32, f32),
    pub scale: f32,
    pub configured: bool,
    /// There is something new to draw.
    pub dirty: bool,
    /// uwc has not yet asked for the next frame.
    pub waiting: bool,
}

impl Panel {
    pub fn new(make: &Maker, qh: &QueueHandle<Shell>, kind: Kind, output: &str, on: &WlOutput, p: &Place) -> Self {
        let name = match kind {
            Kind::Bar => "oblong-bar",
            Kind::Edge => "oblong-edge",
            Kind::Canvas => "oblong-canvas",
            Kind::Launcher => "oblong-launcher",
            Kind::Controls => "oblong-controls",
            Kind::Level => "oblong-level",
            Kind::Notes => "oblong-notifications",
            Kind::Inbox => "oblong-inbox",
            Kind::Calendar => "oblong-calendar",
            Kind::Power => "oblong-power",
            Kind::List => "oblong-list",
            Kind::Shot => "oblong-screenshot",
            Kind::Outside => "oblong-outside",
            Kind::Password => "oblong-password",
            Kind::Dim => "oblong-dim",
            Kind::Message => "oblong-message",
        };
        let surface = make.compositor.create_surface(qh);
        // Without both, it is drawn at a whole scale and uwc makes it fit.
        let viewport = make.fractional.as_ref().and(make.viewporter.as_ref()).map(|v| v.get_viewport(&surface, qh, ()));
        let fractional = viewport
            .as_ref()
            .and(make.fractional.as_ref())
            .map(|f| f.get_fractional_scale(&surface, qh, surface.clone()));
        let layer = make.layers.create_layer_surface(qh, surface, p.layer, Some(name), Some(on));
        layer.set_anchor(p.anchor);
        // (A side that it is not at does not count.)
        layer.set_margin(p.margin, p.margin, p.margin, p.margin + p.x);
        layer.set_exclusive_zone(p.zone);
        layer.set_size(p.size.0, p.size.1);
        if kind == Kind::Dim {
            // What is clicked is what is under it.
            if let Ok(nothing) = Region::new(&make.compositor) {
                layer.wl_surface().set_input_region(Some(nothing.wl_region()));
            }
        }
        if p.keyboard {
            layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        }
        layer.commit();
        let size = (p.size.0 as f32, p.size.1 as f32);
        let output = output.into();
        Self {
            kind,
            output,
            layer,
            viewport,
            fractional,
            zone: p.zone,
            asked: p.size,
            on: p.layer,
            left: p.x,
            size,
            scale: 1.0,
            configured: false,
            dirty: true,
            waiting: false,
        }
    }

    /// It is there, and should be like this.
    pub fn put(&mut self, p: &Place) {
        if (self.zone, self.asked, self.on, self.left) == (p.zone, p.size, p.layer, p.x) {
            return;
        }
        if self.zone != p.zone {
            self.layer.set_exclusive_zone(p.zone);
        }
        if self.asked != p.size {
            self.layer.set_size(p.size.0, p.size.1);
        }
        if self.on != p.layer {
            self.layer.set_layer(p.layer);
        }
        if self.left != p.x {
            self.layer.set_margin(p.margin, p.margin, p.margin, p.margin + p.x);
        }
        (self.zone, self.asked, self.on, self.left) = (p.zone, p.size, p.layer, p.x);
        self.layer.commit();
    }

    pub fn is(&self, s: &WlSurface) -> bool {
        self.layer.wl_surface() == s
    }

    /// Whether the scale comes from fractional-scale, not from the surface's outputs.
    pub fn exact(&self) -> bool {
        self.fractional.is_some()
    }

    pub fn draw(
        &mut self,
        pool: &mut SlotPool,
        fonts: &mut Fonts,
        qh: &QueueHandle<Shell>,
        draw: impl FnOnce(&mut Paper),
    ) {
        let px = |v: f32| (v * self.scale).round().max(1.0) as i32;
        // (One color all over, or none: one px does for that.)
        let plain = matches!(self.kind, Kind::Outside | Kind::Dim) && self.viewport.is_some();
        let (w, h) = if plain { (1, 1) } else { (px(self.size.0), px(self.size.1)) };
        let Ok((buffer, memory)) = pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888) else { return };
        draw(&mut Paper::new(memory, (w, h), self.scale, fonts));
        let surface = self.layer.wl_surface();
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
}

impl Drop for Panel {
    fn drop(&mut self) {
        // (Before the surface itself, which goes with `layer`.)
        if let Some(f) = self.fractional.take() {
            f.destroy();
        }
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
    }
}

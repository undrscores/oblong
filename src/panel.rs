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

impl Kind {
    /// What uwc knows it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Bar => "oblong-bar",
            Self::Edge => "oblong-edge",
            Self::Canvas => "oblong-canvas",
            Self::Launcher => "oblong-launcher",
            Self::Controls => "oblong-controls",
            Self::Level => "oblong-level",
            Self::Notes => "oblong-notifications",
            Self::Inbox => "oblong-inbox",
            Self::Calendar => "oblong-calendar",
            Self::Power => "oblong-power",
            Self::List => "oblong-list",
            Self::Shot => "oblong-screenshot",
            Self::Outside => "oblong-outside",
            Self::Password => "oblong-password",
            Self::Dim => "oblong-dim",
            Self::Message => "oblong-message",
        }
    }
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
    /// Which part of a change of its size is on the left of it, and above it.
    grows: (f32, f32),
    /// How it lay lately, the last first: from the left, and its size.
    lay: [(f32, f32, f32); 3],
    pub scale: f32,
    pub configured: bool,
    /// There is something new to draw.
    pub dirty: bool,
    /// uwc has not yet asked for the next frame.
    pub waiting: bool,
}

impl Panel {
    pub fn new(make: &Maker, qh: &QueueHandle<Shell>, kind: Kind, output: &str, on: &WlOutput, p: &Place) -> Self {
        let name = kind.name();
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
        // (On neither side: in the middle.)
        let side = |near, far| match (p.anchor.contains(near), p.anchor.contains(far)) {
            (true, _) => 0.0,
            (false, true) => 1.0,
            (false, false) => 0.5,
        };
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
            grows: (side(Anchor::LEFT, Anchor::RIGHT), side(Anchor::TOP, Anchor::BOTTOM)),
            lay: [(p.x as f32, size.0, size.1); 3],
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
        self.lies(p.size.0 as f32, p.size.1 as f32);
        self.layer.commit();
    }

    /// uwc made this of the size that was asked for.
    pub fn sized(&mut self, w: u32, h: u32) {
        self.size = (if w > 0 { w as f32 } else { self.size.0 }, if h > 0 { h as f32 } else { self.size.1 });
        self.lies(self.size.0, self.size.1);
    }

    fn lies(&mut self, w: f32, h: f32) {
        let now = (self.left as f32, w, h);
        if self.lay[0] != now {
            self.lay = [now, self.lay[0], self.lay[1]];
        }
    }

    /// The pointer was at one of these places on the panel and is at the other: it was the panel that moved, not the
    /// pointer. (One in the middle of the screen does when it gets higher. The pointer chooses what it is moved to, not
    /// what comes to lie under it.)
    pub fn moved_itself(&self, was: (f32, f32), now: (f32, f32)) -> bool {
        moved_itself(self.grows, &self.lay, was, now)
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

type Lies = (f32, f32, f32);

fn moved_itself(grows: (f32, f32), lay: &[Lies], was: (f32, f32), now: (f32, f32)) -> bool {
    // Where on the screen that is, from the point of it that stays where it is.
    let on = |p: (f32, f32), l: &Lies| (l.0 + p.0 - grows.0 * l.1, p.1 - grows.1 * l.2);
    // (In the middle of the screen with an odd height is half a px beside it.)
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.6 && (a.1 - b.1).abs() < 0.6;
    lay.iter().any(|a| lay.iter().any(|b| a != b && near(on(was, a), on(now, b))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_that_gets_higher_under_the_pointer() {
        let middle = |was, now| moved_itself((0.5, 0.5), &[(0.0, 300.0, 200.0), (0.0, 300.0, 100.0)], was, now);
        assert!(middle((10.0, 60.0), (10.0, 110.0)), "50 px of it are above now");
        assert!(middle((10.0, 110.0), (10.0, 60.0)), "or were");
        assert!(!middle((10.0, 60.0), (10.0, 61.0)) && !middle((10.0, 60.0), (11.0, 110.0)), "the pointer moved");
        let (bar, lay) = ((0.0, 0.0), [(5.0, 300.0, 200.0), (0.0, 300.0, 100.0)]);
        assert!(!moved_itself(bar, &lay, (10.0, 60.0), (10.0, 110.0)), "under the bar it only grows downwards");
        assert!(moved_itself(bar, &lay, (10.0, 60.0), (5.0, 60.0)), "it lies further to the right");
    }
}

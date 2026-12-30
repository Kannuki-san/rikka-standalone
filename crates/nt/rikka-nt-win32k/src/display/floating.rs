use rikka_wayland::EventLoop;
use rikka_wayland_client::wl_buffer::WlBuffer;
use rikka_wayland_client::wl_surface::WlSurface;
use rikka_wayland_client::wp_viewport::WpViewport;
use rikka_wayland_client::zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1};
use rikka_wayland_client::zwlr_layer_surface_v1::{
    self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1,
};

use super::seat::upload;
use super::stretch::Stretch;
use super::worker::{Globals, State};
use super::{Floating, Keyboard};
use crate::geometry::{Point, Rect};
use crate::input;

const NAMESPACE: &str = "rikka-nt";
pub(super) const SCRIM: u32 = u32::MAX;
pub(super) const OUTSIDE: u32 = u32::MAX - 1;

#[derive(Debug)]
pub(super) struct Scrim {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    buffer: WlBuffer,
}

#[derive(Debug)]
pub(super) struct Float {
    pub(super) layer: ZwlrLayerSurfaceV1,
    keyboard: Keyboard,
    scrim: Option<Scrim>,
}

impl Scrim {
    fn new(
        globals: &Globals,
        shell: &ZwlrLayerShellV1,
        key: u32,
        keyboard: KeyboardInteractivity,
    ) -> Option<Self> {
        let viewporter = globals.viewporter.as_ref()?;
        let buffer = upload(globals, 1, 1, &[0]).ok()?;
        let surface = globals.compositor.create_surface().with_key(key);
        let layer = Float::layer(shell, &surface, key);
        layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(keyboard);
        surface.commit();
        Some(Self {
            viewport: viewporter.get_viewport(&surface),
            surface,
            layer,
            buffer,
        })
    }

    pub(super) fn outside(globals: &Globals) -> Option<Self> {
        let shell = globals.layers.as_ref()?;
        Self::new(globals, shell, OUTSIDE, KeyboardInteractivity::None)
    }

    pub(super) fn take_presses(&self) {
        self.surface.set_input_region(None);
        self.surface.commit();
    }

    pub(super) fn let_presses_through(&self, globals: &Globals) {
        let nothing = globals.compositor.create_region();
        self.surface.set_input_region(Some(&nothing));
        nothing.destroy();
        self.surface.commit();
    }

    fn configured(&self, serial: u32, width: u32, height: u32) {
        self.layer.ack_configure(serial);
        self.viewport
            .set_destination(width.max(1) as i32, height.max(1) as i32);
        self.surface.attach(Some(&self.buffer), 0, 0);
        self.surface.damage_buffer(0, 0, 1, 1);
        self.surface.commit();
    }
}

impl Drop for Scrim {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.layer.destroy();
        self.surface.destroy();
        self.buffer.destroy();
    }
}

impl Float {
    pub(super) fn layer(
        shell: &ZwlrLayerShellV1,
        surface: &WlSurface,
        key: u32,
    ) -> ZwlrLayerSurfaceV1 {
        shell
            .get_layer_surface(surface, None, Layer::Overlay, NAMESPACE)
            .with_key(key)
    }

    pub(super) fn new(
        globals: &Globals,
        shell: &ZwlrLayerShellV1,
        layer: ZwlrLayerSurfaceV1,
        part: Rect,
        floating: Floating,
    ) -> Self {
        let scrim = match floating.keyboard {
            Keyboard::Owner(_) => {
                Scrim::new(globals, shell, SCRIM, KeyboardInteractivity::Exclusive)
            }
            Keyboard::Own | Keyboard::OwnUntilPressedOutside | Keyboard::None => None,
        };
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(match floating.keyboard {
            Keyboard::Own | Keyboard::OwnUntilPressedOutside => KeyboardInteractivity::OnDemand,
            Keyboard::Owner(_) | Keyboard::None => KeyboardInteractivity::None,
        });
        let float = Self {
            layer,
            keyboard: floating.keyboard,
            scrim,
        };
        float.place(floating.at);
        float.size(part);
        float
    }

    pub(super) fn takes_keyboard_as(&self, floating: &Floating) -> bool {
        self.keyboard == floating.keyboard
    }

    pub(super) fn place(&self, at: Point) {
        let at = Stretch::usual().point(at);
        self.layer.set_margin(at.y, 0, 0, at.x);
    }

    pub(super) fn size(&self, part: Rect) {
        let stretch = Stretch::usual();
        let side = |side: i32| stretch.side(side).max(1) as u32;
        self.layer.set_size(side(part.width()), side(part.height()));
    }

    pub(super) fn end(&self) {
        self.layer.destroy();
    }

    pub(super) fn menu_owner(&self) -> Option<u32> {
        match self.keyboard {
            Keyboard::Owner(owner) if self.scrim.is_some() => Some(owner),
            _ => None,
        }
    }

    pub(super) fn ends_outside(&self) -> bool {
        self.keyboard == Keyboard::OwnUntilPressedOutside
    }

    pub(super) fn release_keyboard(&self, surface: &WlSurface) {
        for keyboard in [KeyboardInteractivity::None, KeyboardInteractivity::OnDemand] {
            self.layer.set_keyboard_interactivity(keyboard);
            surface.commit();
        }
    }
}

pub(super) fn listen(events: &mut EventLoop<State>) {
    events.on::<ZwlrLayerSurfaceV1>(|state, layer, event| match event {
        zwlr_layer_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } => {
            let window = layer.key::<u32>().unwrap_or_default();
            if matches!(window, SCRIM | OUTSIDE) {
                let floats = state.windows.values().filter_map(|shown| shown.float());
                let mut scrims = floats
                    .filter_map(|float| float.scrim.as_ref())
                    .chain(&state.outside);
                if let Some(scrim) = scrims.find(|scrim| scrim.layer == layer) {
                    scrim.configured(serial, width, height);
                }
            } else {
                state.configured(window, serial);
            }
        }
        zwlr_layer_surface_v1::Event::Closed => match layer.key::<u32>() {
            Some(OUTSIDE) => state.outside = None,
            Some(SCRIM) | None => {}
            Some(window) => input::popup_dismissed(window),
        },
        _ => {}
    });
}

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
use crate::geometry::Rect;
use crate::input;

const NAMESPACE: &str = "rikka-nt";
pub(super) const SCRIM: u32 = u32::MAX;

#[derive(Debug)]
struct Scrim {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    buffer: WlBuffer,
    owner: u32,
}

#[derive(Debug)]
pub(super) struct Float {
    pub(super) layer: ZwlrLayerSurfaceV1,
    scrim: Option<Scrim>,
}

impl Scrim {
    fn new(globals: &Globals, shell: &ZwlrLayerShellV1, owner: u32) -> Option<Self> {
        let viewporter = globals.viewporter.as_ref()?;
        let buffer = upload(globals, 1, 1, &[0]).ok()?;
        let surface = globals.compositor.create_surface().with_key(SCRIM);
        let layer = Float::layer(shell, &surface, SCRIM);
        layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT | Anchor::BOTTOM);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        surface.commit();
        Some(Self {
            viewport: viewporter.get_viewport(&surface),
            surface,
            layer,
            buffer,
            owner,
        })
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
            Keyboard::Owner(owner) => Scrim::new(globals, shell, owner),
            Keyboard::Own | Keyboard::None => None,
        };
        let at = Stretch::usual().point(floating.at);
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_exclusive_zone(-1);
        layer.set_margin(at.y, 0, 0, at.x);
        layer.set_keyboard_interactivity(if floating.keyboard == Keyboard::Own {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        });
        let float = Self { layer, scrim };
        float.size(part);
        float
    }

    pub(super) fn size(&self, part: Rect) {
        let stretch = Stretch::usual();
        let side = |side: i32| stretch.side(side).max(1) as u32;
        self.layer.set_size(side(part.width()), side(part.height()));
    }

    pub(super) fn end(&self) {
        self.layer.destroy();
    }

    pub(super) fn owner(&self) -> Option<u32> {
        self.scrim.as_ref().map(|scrim| scrim.owner)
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
            if window == SCRIM {
                let mut floats = state.windows.values().filter_map(|shown| shown.float());
                let scrim = floats
                    .find_map(|float| float.scrim.as_ref().filter(|scrim| scrim.layer == layer));
                if let Some(scrim) = scrim {
                    scrim.configured(serial, width, height);
                }
            } else {
                state.configured(window, serial);
            }
        }
        zwlr_layer_surface_v1::Event::Closed => {
            if let Some(window) = layer.key::<u32>().filter(|window| *window != SCRIM) {
                input::popup_dismissed(window);
            }
        }
        _ => {}
    });
}

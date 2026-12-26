use std::collections::HashMap;
use std::os::fd::{AsFd as _, OwnedFd};
use std::time::{Duration, Instant};

use rikka_wayland::{Display, EventLoop};
use rikka_wayland_client::Route;
use rikka_wayland_client::wl_buffer::WlBuffer;
use rikka_wayland_client::wl_data_device::{self, WlDataDevice};
use rikka_wayland_client::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use rikka_wayland_client::wl_data_offer::{self, WlDataOffer};
use rikka_wayland_client::wl_data_source::{self, WlDataSource};
use rikka_wayland_client::wl_seat::WlSeat;
use rikka_wayland_client::wl_surface::WlSurface;

use super::seat::upload;
use super::stretch::Stretch;
use super::toplevel::Shown;
use super::worker::{Globals, State};
use crate::dragging::{self, EFFECT_COPY, EFFECT_LINK, EFFECT_MOVE, Picture, Start};
use crate::geometry::Point;

const REPEAT: Duration = Duration::from_millis(50);

#[derive(Debug)]
struct Hovering {
    offer: WlDataOffer,
    serial: u32,
    types: Vec<String>,
    window: u32,
    at: Point,
    due: Instant,
}

#[derive(Debug)]
struct Outgoing {
    source: WlDataSource,
    icon: Option<(WlSurface, WlBuffer)>,
    effect: u32,
}

impl Outgoing {
    fn end(self) {
        self.source.destroy();
        if let Some((surface, buffer)) = self.icon {
            surface.destroy();
            buffer.destroy();
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Dragging {
    manager: Option<WlDataDeviceManager>,
    device: Option<WlDataDevice>,
    described: (Vec<String>, u32),
    hovering: Option<Hovering>,
    dropped: Option<WlDataOffer>,
    outgoing: Option<Outgoing>,
}

fn actions_of(effects: u32) -> DndAction {
    let mut actions = DndAction::empty();
    if effects & (EFFECT_COPY | EFFECT_LINK) != 0 {
        actions |= DndAction::COPY;
    }
    if effects & EFFECT_MOVE != 0 {
        actions |= DndAction::MOVE;
    }
    actions
}

fn effects_of(actions: DndAction) -> u32 {
    let mut effects = 0;
    if actions.intersects(DndAction::COPY | DndAction::ASK) {
        effects |= EFFECT_COPY | EFFECT_LINK;
    }
    if actions.intersects(DndAction::MOVE | DndAction::ASK) {
        effects |= EFFECT_MOVE;
    }
    effects
}

impl Dragging {
    pub(super) fn new(display: &Display, route: &Route, seat: Option<&WlSeat>) -> Self {
        let manager: Option<WlDataDeviceManager> = display.bind_optional_on(route, 3..=3);
        let device = manager
            .as_ref()
            .zip(seat)
            .map(|(manager, seat)| manager.get_data_device(seat));
        Self {
            manager,
            device,
            ..Self::default()
        }
    }

    pub(super) fn listen(events: &mut EventLoop<State>) {
        events.on::<WlDataDevice>(|state, _, event| {
            state.dragging.hovered(&state.windows, event);
        });
        events.on::<WlDataOffer>(|state, _, event| state.dragging.described(event));
        events.on::<WlDataSource>(|state, source, event| state.dragging.taken(&source, event));
    }

    fn described(&mut self, event: wl_data_offer::Event) {
        match event {
            wl_data_offer::Event::Offer { mime_type } => self.described.0.push(mime_type),
            wl_data_offer::Event::SourceActions { source_actions } => {
                self.described.1 = effects_of(source_actions);
            }
            _ => {}
        }
    }

    fn hovered(&mut self, windows: &HashMap<u32, Shown>, event: wl_data_device::Event) {
        let pixel = |window: u32, x: f64, y: f64| {
            let shown = windows.get(&window);
            let stretch = shown.map_or_else(Stretch::usual, |shown| shown.stretch);
            stretch.pixel(x, y)
        };
        match event {
            wl_data_device::Event::DataOffer { .. } => self.described = Default::default(),
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id: Some(offer),
            } => {
                let window = surface.key::<u32>().unwrap_or_default();
                let (types, effects) = std::mem::take(&mut self.described);
                let at = pixel(window, x, y);
                self.hovering = Some(Hovering {
                    offer,
                    serial,
                    types: types.clone(),
                    window,
                    at,
                    due: Instant::now() + REPEAT,
                });
                dragging::entered(window, at, types, effects);
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                if let Some(hovering) = &mut self.hovering {
                    hovering.at = pixel(hovering.window, x, y);
                    hovering.due = Instant::now() + REPEAT;
                    dragging::moved(hovering.window, hovering.at);
                }
            }
            wl_data_device::Event::Leave => {
                if let Some(hovering) = self.hovering.take() {
                    hovering.offer.destroy();
                    dragging::left();
                }
            }
            wl_data_device::Event::Drop => {
                if let Some(hovering) = self.hovering.take() {
                    if dragging::dropped() {
                        self.dropped = Some(hovering.offer);
                    } else {
                        hovering.offer.destroy();
                    }
                }
            }
            wl_data_device::Event::Selection { id: Some(offer) } => {
                self.described = Default::default();
                offer.destroy();
            }
            _ => {}
        }
    }

    pub(super) fn answer(&self, effect: u32) {
        let Some(hovering) = &self.hovering else {
            return;
        };
        let actions = actions_of(effect);
        let accepted = hovering.types.first().filter(|_| !actions.is_empty());
        let accepted = accepted.map(String::as_str);
        hovering.offer.accept(hovering.serial, accepted);
        let preferred = if actions.contains(DndAction::MOVE) {
            DndAction::MOVE
        } else {
            actions
        };
        hovering.offer.set_actions(actions, preferred);
    }

    pub(super) fn fetch(&self, mime: &str, to: &OwnedFd) {
        let hovering = self.hovering.as_ref().map(|hovering| &hovering.offer);
        if let Some(offer) = hovering.or(self.dropped.as_ref()) {
            offer.receive(mime, to.as_fd());
        }
    }

    pub(super) fn finish(&mut self, effect: u32) {
        if let Some(offer) = self.dropped.take() {
            let actions = actions_of(effect);
            if !actions.is_empty() {
                offer.finish();
            }
            offer.destroy();
        }
    }

    pub(super) fn repeat_due(&self) -> Option<Instant> {
        self.hovering.as_ref().map(|hovering| hovering.due)
    }

    pub(super) fn repeat(&mut self, now: Instant) {
        if let Some(hovering) = &mut self.hovering
            && hovering.due <= now
        {
            hovering.due = now + REPEAT;
            dragging::moved(hovering.window, hovering.at);
        }
    }

    pub(super) fn start(
        &mut self,
        globals: &Globals,
        origin: Option<&WlSurface>,
        serial: u32,
        start: Start,
    ) {
        let (Some(manager), Some(device), Some(origin), None) =
            (&self.manager, &self.device, origin, &self.outgoing)
        else {
            dragging::ended(None);
            return;
        };
        let source = manager.create_data_source();
        for mime in &start.types {
            source.offer(mime);
        }
        source.set_actions(actions_of(start.effects));
        let icon = start.picture.and_then(|picture| icon(globals, &picture));
        let surface = icon.as_ref().map(|(surface, _)| surface);
        device.start_drag(Some(&source), origin, surface, serial);
        if let Some((surface, _)) = &icon {
            surface.commit();
        }
        self.outgoing = Some(Outgoing {
            source,
            icon,
            effect: 0,
        });
    }

    pub(super) fn cancel(&mut self) {
        if let Some(outgoing) = self.outgoing.take() {
            outgoing.end();
            dragging::ended(None);
        }
    }

    fn taken(&mut self, source: &WlDataSource, event: wl_data_source::Event) {
        let Some(outgoing) = self
            .outgoing
            .as_mut()
            .filter(|outgoing| outgoing.source == *source)
        else {
            return;
        };
        match event {
            wl_data_source::Event::Send { mime_type, fd } => dragging::wanted(mime_type, fd),
            wl_data_source::Event::Action { dnd_action } => {
                outgoing.effect = if dnd_action.contains(DndAction::MOVE) {
                    EFFECT_MOVE
                } else if dnd_action.contains(DndAction::COPY) {
                    EFFECT_COPY
                } else {
                    0
                };
                dragging::considered(outgoing.effect);
            }
            wl_data_source::Event::DndDropPerformed => dragging::performed(),
            wl_data_source::Event::DndFinished => {
                let effect = outgoing.effect;
                if let Some(outgoing) = self.outgoing.take() {
                    outgoing.end();
                }
                dragging::ended(Some(effect));
            }
            wl_data_source::Event::Cancelled => self.cancel(),
            _ => {}
        }
    }
}

fn icon(globals: &Globals, picture: &Picture) -> Option<(WlSurface, WlBuffer)> {
    const HAS_OFFSET: u32 = 5;
    let Picture {
        width,
        height,
        grip,
        pixels,
    } = picture;
    let buffer = upload(globals, *width, *height, pixels)
        .inspect_err(|error| tracing::warn!(%error, "failed to upload dragged picture"))
        .ok()?;
    let surface = globals.compositor.via(&Route::discard()).create_surface();
    if surface.version() >= HAS_OFFSET {
        surface.offset(-grip.x, -grip.y);
        surface.attach(Some(&buffer), 0, 0);
    } else {
        surface.attach(Some(&buffer), -grip.x, -grip.y);
    }
    surface.damage_buffer(0, 0, *width, *height);
    Some((surface, buffer))
}

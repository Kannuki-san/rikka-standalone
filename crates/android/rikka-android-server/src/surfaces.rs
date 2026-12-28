use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::sync::Arc;

use rikka_android_binder::{Binder, Call, Caller, Error, Object, Reader, Result, Writer};
use rikka_android_interfaces::android::gui::{
    DisplayStatInfo, FrameEvent, ISurfaceComposer, ISurfaceComposerClient,
    ISurfaceComposerClientServer, OverlayProperties,
};
use rikka_android_types::{NativeSurface, SurfaceControl};

use crate::System;
use crate::activities::Token;
use crate::completions::{Changed, HeldFrames};
use crate::presenter::{BufferCache, MOST_ACQUIRED, Shown};
use crate::transactions::{Change, Transaction};
use crate::vsync::Vsync;

const DESCRIPTOR: &str = "android.ui.ISurfaceComposer";
const SET_TRANSACTION_STATE: u32 = 8;
const RGBA_8888: i32 = 1;
const HIDDEN: i32 = 1 << 2;
const NOT_ROOTED: i32 = 1 << 15;
const KIND_MASK: i32 = 0xf << 16;
const EFFECT: i32 = 2 << 16;
const STARTS_HIDDEN: u32 = 1;

/// A layer of the screen, one of a tree.
#[derive(Clone, Debug)]
pub(crate) struct Layer {
    pub(crate) name: String,
    pub(crate) handle: Binder,
    pub(crate) parent: Option<i32>,
    /// The task whose window it is in, for a layer without a parent.
    pub(crate) task: Option<i32>,
    pub(crate) z: i32,
    pub(crate) relative_to: Option<i32>,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) scale: [f32; 2],
    /// Left, top, right and bottom, or nothing where it is not cut.
    pub(crate) crop: Option<[f32; 4]>,
    pub(crate) alpha: f32,
    pub(crate) color: Option<[f32; 3]>,
    pub(crate) flags: u32,
    pub(crate) transform: u32,
    pub(crate) destination: Option<[i32; 4]>,
    pub(crate) buffer: Option<Arc<Shown>>,
    /// Whether it is made of a color alone.
    pub(crate) is_effect: bool,
    release_channel: Option<Arc<OwnedFd>>,
    held: HeldFrames,
    frame: u64,
    previous_frame: u64,
}

/// All layers by their numbers.
#[derive(Debug, Default)]
pub(crate) struct Surfaces {
    pub(crate) layers: BTreeMap<i32, Layer>,
    last: i32,
    client: Option<Binder>,
    pub(crate) cache: BufferCache,
}

impl Surfaces {
    fn add(&mut self, name: &str, parent: Option<i32>, task: Option<i32>, is_hidden: bool) -> i32 {
        self.last += 1;
        let layer = Layer {
            name: name.to_owned(),
            handle: Binder::new(Token("android.gui.LayerHandle")),
            parent,
            task,
            z: 0,
            relative_to: None,
            x: 0.0,
            y: 0.0,
            scale: [1.0; 2],
            crop: None,
            alpha: 1.0,
            color: None,
            flags: if is_hidden { STARTS_HIDDEN } else { 0 },
            transform: 0,
            destination: None,
            buffer: None,
            is_effect: false,
            release_channel: None,
            held: HeldFrames::default(),
            frame: 0,
            previous_frame: 0,
        };
        self.layers.insert(self.last, layer);
        self.last
    }

    /// Adds the layer everything in a window of an app lies in.
    pub(crate) fn add_window(
        &mut self,
        name: &str,
        task: i32,
        above: Option<i32>,
        kind: i32,
    ) -> i32 {
        let number = self.add(name, above, above.is_none().then_some(task), true);
        const MEDIA_WINDOWS: [i32; 2] = [1001, 1004];
        if let Some(layer) = self.layers.get_mut(&number) {
            layer.z = match MEDIA_WINDOWS.contains(&kind) {
                true => -1,
                false => number,
            };
        }
        number
    }

    pub(crate) fn place(&mut self, number: i32, x: f32, y: f32) {
        if let Some(layer) = self.layers.get_mut(&number) {
            (layer.x, layer.y) = (x, y);
        }
    }

    pub(crate) fn show(&mut self, number: i32, is_shown: bool) {
        if let Some(layer) = self.layers.get_mut(&number) {
            match is_shown {
                true => layer.flags &= !STARTS_HIDDEN,
                false => layer.flags |= STARTS_HIDDEN,
            }
        }
    }

    /// Puts the layer of a handle into another one.
    pub(crate) fn put_into(&mut self, handle: &Binder, around: i32) {
        if let Some(layer) = self
            .find(handle)
            .and_then(|number| self.layers.get_mut(&number))
        {
            layer.parent = Some(around);
        }
    }

    /// Forgets a layer and all in it.
    pub(crate) fn remove(&mut self, number: i32) {
        self.layers.remove(&number);
        let inside: Vec<_> = self
            .layers
            .iter()
            .filter(|(_, layer)| layer.parent == Some(number))
            .map(|(number, _)| *number)
            .collect();
        inside.into_iter().for_each(|number| self.remove(number));
    }

    pub(crate) fn serve(&mut self, client: Binder) {
        self.client = Some(client);
    }

    /// A layer as apps hold it.
    pub(crate) fn control(&self, number: i32, width: i32, height: i32) -> Option<SurfaceControl> {
        let layer = self.layers.get(&number)?;
        Some(SurfaceControl {
            width,
            height,
            native: Some(NativeSurface {
                client: self.client.clone(),
                handle: Some(layer.handle.clone()),
                layer: number,
                name: Some(layer.name.clone()),
                transform_hint: 0,
                width,
                height,
                format: RGBA_8888,
            }),
        })
    }

    pub(crate) fn find(&self, handle: &Binder) -> Option<i32> {
        let mut layers = self.layers.iter();
        layers
            .find(|(_, layer)| layer.handle == *handle)
            .map(|(number, _)| *number)
    }

    /// What an app is told about a layer it has changed.
    pub(crate) fn changed(&self, handle: &Binder) -> Option<Changed> {
        let layer = self.layers.get(&self.find(handle)?)?;
        Some(Changed {
            surface: handle.clone(),
            frame: layer.frame,
            previous_frame: layer.previous_frame,
            held: layer.held.clone(),
        })
    }

    pub(crate) fn apply(&mut self, change: Change, vsync: &Arc<Vsync>) {
        let of_handle =
            |handle: &Option<Binder>| handle.as_ref().and_then(|handle| self.find(handle));
        let Some(number) = of_handle(&change.surface) else {
            return;
        };
        let parent = change.parent.as_ref().map(&of_handle);
        let relative_to = change.relative_to.as_ref().map(&of_handle);
        let Some(layer) = self.layers.get_mut(&number) else {
            return;
        };
        if let Some((x, y)) = change.position {
            (layer.x, layer.y) = (x, y);
        }
        if let Some(z) = change.z {
            layer.z = z;
            layer.relative_to = relative_to.flatten();
        }
        if let Some(parent) = parent {
            layer.parent = parent;
            layer.task = None;
        }
        if let Some(scale) = change.scale {
            layer.scale = scale;
        }
        if let Some(crop) = change.crop {
            let is_empty = crop[2] <= crop[0] || crop[3] <= crop[1];
            layer.crop = (!is_empty).then_some(crop);
        }
        if let Some(alpha) = change.alpha {
            layer.alpha = alpha;
        }
        if let Some(color) = change.color {
            layer.color = (color[0] >= 0.0).then_some(color);
        }
        if let Some((flags, mask)) = change.flags {
            layer.flags = layer.flags & !mask | flags & mask;
        }
        if let Some(transform) = change.transform {
            layer.transform = transform;
        }
        if let Some(destination) = change.destination {
            let is_empty = destination[2] <= destination[0] || destination[3] <= destination[1];
            layer.destination = (!is_empty).then_some(destination);
        }
        if let Some(channel) = change.release_channel {
            layer.release_channel = Some(Arc::new(channel));
        }
        if let Some(buffer) = change.buffer {
            let channel = layer.release_channel.clone();
            if let Some(buffer) = &buffer {
                layer.previous_frame = std::mem::replace(&mut layer.frame, buffer.frame);
            }
            let shown =
                buffer.and_then(|buffer| self.cache.take(buffer, channel, &layer.held, vsync));
            if let Some(replaced) = &layer.buffer {
                replaced.replace_at(vsync.next_frame());
            }
            layer.buffer = shown.map(Arc::new);
        }
    }
}

/// Makes layers for an app.
struct ComposerClient(Arc<System>);

impl ISurfaceComposerClient for ComposerClient {
    fn create_surface(&self, _: Caller, data: &mut Reader, answer: &mut Writer) -> Result<()> {
        let name = data.optional_string()?.unwrap_or_default();
        let flags = data.i32()?;
        let parent = data.binder()?;
        let mut state = self.0.state.lock();
        let parent = parent.and_then(|parent| state.surfaces.find(&parent));
        if parent.is_none() && flags & NOT_ROOTED == 0 {
            tracing::debug!(name, "app makes a layer outside of its windows");
        }
        let number = state.surfaces.add(&name, parent, None, flags & HIDDEN != 0);
        let Some(layer) = state.surfaces.layers.get_mut(&number) else {
            return Err(Error::Dead);
        };
        layer.is_effect = flags & KIND_MASK == EFFECT;
        let handle = layer.handle.clone();
        answer.i32(1);
        answer.sized(|answer| {
            answer.binder(Some(&handle));
            answer.i32(number);
            answer.string(&name);
            answer.i32(0);
        });
        Ok(())
    }

    fn clear_layer_frame_stats(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn get_scheduling_policy(
        &self,
        _: Caller,
    ) -> Result<Option<rikka_android_interfaces::android::gui::SchedulingPolicy>> {
        Ok(Some(Default::default()))
    }
}

/// Makes and changes layers, over the two interfaces programs know for that.
pub(crate) struct Composer(pub(crate) Arc<System>);

impl Composer {
    pub(crate) fn client(system: &Arc<System>) -> Binder {
        Binder::new(ISurfaceComposerClientServer(ComposerClient(Arc::clone(
            system,
        ))))
    }
}

impl ISurfaceComposer for Composer {
    fn create_connection(&self, _: Caller) -> Result<Option<Binder>> {
        Ok(Some(Self::client(&self.0)))
    }

    fn create_display_event_connection(
        &self,
        _: Caller,
        _: rikka_android_interfaces::android::gui::i_surface_composer::EventRegistration,
        _: Option<Binder>,
    ) -> Result<Option<Binder>> {
        self.0.vsync.connect().map(Some)
    }

    fn get_supported_frame_timestamps(&self, _: Caller) -> Result<Vec<FrameEvent>> {
        use FrameEvent as Event;
        Ok(vec![
            Event::REQUESTED_PRESENT,
            Event::ACQUIRE,
            Event::LATCH,
            Event::DEQUEUE_READY,
        ])
    }

    fn get_display_stats(&self, _: Caller, _: Option<Binder>) -> Result<Option<DisplayStatInfo>> {
        let (vsync_time, vsync_period) = self.0.vsync.latest();
        Ok(Some(DisplayStatInfo {
            vsync_time,
            vsync_period,
        }))
    }

    fn get_overlay_support(&self, _: Caller) -> Result<Option<OverlayProperties>> {
        Ok(Some(OverlayProperties::default()))
    }

    fn get_physical_display_ids(&self, _: Caller) -> Result<Vec<i64>> {
        Ok(vec![0])
    }

    fn is_wide_color_display(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(false)
    }

    fn get_protected_content_support(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn get_gpu_context_priority(&self, _: Caller) -> Result<i32> {
        const MEDIUM: i32 = 0x3102;
        Ok(MEDIUM)
    }

    fn get_max_acquired_buffer_count(&self, _: Caller) -> Result<i32> {
        Ok(MOST_ACQUIRED as i32)
    }

    fn get_hdr_output_conversion_support(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn get_scheduling_policy(
        &self,
        _: Caller,
    ) -> Result<Option<rikka_android_interfaces::android::gui::SchedulingPolicy>> {
        Ok(Some(Default::default()))
    }
}

/// The older interface, over which transactions still come.
pub(crate) struct LegacyComposer(pub(crate) Arc<System>);

impl Object for LegacyComposer {
    fn descriptor(&self) -> &str {
        DESCRIPTOR
    }

    fn transact(&self, mut call: Call) -> Result<Writer> {
        call.data.interface()?;
        match call.code {
            SET_TRANSACTION_STATE => {
                let transaction = Transaction::read(&mut call.data)
                    .inspect_err(|error| tracing::error!(%error, "failed to read transaction"))?;
                self.0.transact(transaction);
                let mut answer = Writer::new();
                answer.i32(0);
                Ok(answer)
            }
            code => Err(Error::UnknownTransaction(code)),
        }
    }
}

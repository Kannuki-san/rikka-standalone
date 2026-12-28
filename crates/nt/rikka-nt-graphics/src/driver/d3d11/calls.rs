use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;

use ash::vk;
use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{
    Argument as _, CONTROL_LEN, LONGEST_CONTENTS, Postponed, User, Width, call_function, copy_out,
};
use rikka_nt_shader::{Interface, Stage};
use rikka_sync::Mutex;
use smallvec::SmallVec;

use super::present::Presenter;
use super::result::{self, FAILED};
use super::sharing::Sharing;
use crate::driver::fields::{Address, Handles, Record, Request, read_table, requests};
use crate::driver::immediate::bound::{
    Bound, CONSTANT_BUFFERS, Constants, Dirty, IndexBuffer, Origin, Predicate, RESOURCES, SAMPLERS,
    STAGES, STREAMS, Slotted as _, StreamTarget, VERTEX_BUFFERS, VIEWPORTS, VIEWS, VertexBuffer,
    exchange, put,
};
use crate::driver::immediate::context::{Clear, Context, Garbage};
use crate::driver::immediate::copy::{Area, Staged, bytes_of, fill_linear, write_mapped};
use crate::driver::immediate::draw::Drawn;
use crate::driver::immediate::query::Query;
use crate::driver::immediate::recorder::Recorder;
use crate::driver::immediate::resource::{
    Contained, Contents, CreateResource, LONGEST_CONSTANTS, Resource, Subresource, read_request,
    usage,
};
use crate::driver::immediate::shader::{Capture, CreateWithStreams, Shader, read_streams};
use crate::driver::immediate::storage::{Place, Storage};
use crate::driver::immediate::view::{
    CreateDepthView, CreateView, Seen, ShaderView, TargetView, read_view,
};
use crate::driver::immediate::window::Lead;
use crate::driver::signature::{
    StageSignatures, TessellationSignatures, patch_interface, read_code, stage_interface,
};
use crate::driver::slot::{SLOT_LEN, Slot};
use crate::driver::state::Sampler;
use crate::driver::state::{
    Blend, BlendRequest, DepthRequest, InputElement, InputLayout, RasterRequest, SamplerRequest,
    TARGETS, sampler_key,
};
use crate::driver::{area_of, cubin};
use crate::gpu::{ClearValue, Device, Error, Format, Shown, Uploads};

const STILL_DRAWING: u32 = 0x887b_0001;

type Few<T> = SmallVec<[Option<T>; 8]>;

pub(super) struct DeviceState {
    pub(super) device: &'static Device,
    pub(super) recorder: Recorder<Context>,
    uploads: Mutex<Uploads>,
    mapped: Mutex<Vec<(&'static Resource, u32, &'static Place)>>,
    pub(super) lead: Arc<Lead>,
    runtime: u64,
    set_error: u64,
    tidy_up: u64,
    tidied: AtomicU64,
    pub(super) presenter: Presenter,
    pub(super) sharing: Sharing,
    pub(super) context: u32,
    postponed: Option<Postponed>,
    shown: Mutex<Showing>,
    last: Mutex<Vec<Work>>,
}

#[derive(Clone, Copy, Debug, Default)]
enum Showing {
    #[default]
    None,
    Next,
    Last(Shown),
}

const SET_ERROR: usize = 0;
const PERFORM_AMORTIZED_PROCESSING: usize = 34;

type Work = Box<dyn FnOnce(&mut Context) -> Result<(), Error> + Send>;

pub(super) type Owner = Slot<DeviceState>;

impl DeviceState {
    pub(super) fn new(
        device: &'static Device,
        handle: u64,
        runtime: u64,
        callbacks: u64,
        presenter: Presenter,
        sharing: Sharing,
    ) -> Result<Self, NtStatus> {
        let recorder = Recorder::new(device, |context| context).map_err(|error| {
            tracing::error!("failed to start recording thread: {error}");
            NtStatus::NO_MEMORY
        })?;
        Ok(Self {
            device,
            uploads: Mutex::new(Uploads::new(recorder.timeline().clone())),
            recorder,
            mapped: Mutex::default(),
            lead: Arc::default(),
            runtime,
            set_error: read_table(callbacks, SET_ERROR)?,
            tidy_up: read_table(callbacks, PERFORM_AMORTIZED_PROCESSING)?,
            tidied: AtomicU64::new(0),
            presenter,
            sharing,
            context: crate::schedule::opened(),
            postponed: match Width::of_process() {
                Width::Narrow => Some(Postponed::new(handle + SLOT_LEN)?),
                Width::Wide => None,
            },
            shown: Mutex::default(),
            last: Mutex::default(),
        })
    }

    pub(super) fn settle(&self) {
        let Some(postponed) = &self.postponed else {
            return;
        };
        self.recorder.post_calls(postponed);
        for work in std::mem::take(&mut *self.last.lock()) {
            self.recorder.post(work);
        }
    }

    fn post_last<W>(&self, work: W)
    where
        W: FnOnce(&mut Context) -> Result<(), Error> + Send + 'static,
    {
        if self.postponed.as_ref().is_some_and(Postponed::is_waiting) {
            self.last.lock().push(Box::new(work));
        } else {
            self.recorder.post(work);
        }
    }

    pub(super) fn hand_over_all(&self) {
        self.settle();
        self.recorder
            .post(|context| context.submit(&[], &[]).map(drop));
        if self.sharing.has_fences() {
            self.recorder.hand_over();
        } else {
            drop(self.recorder.settled());
        }
    }

    fn finish(&self) {
        self.hand_over_all();
        drop(self.recorder.settled());
        let timeline = self.recorder.timeline();
        timeline.wait(timeline.submitted());
    }

    pub(super) fn have_tidied(&self) {
        if self.recorder.is_within() {
            return;
        }
        if let Err(status) = call_function(self.tidy_up, &[self.runtime]) {
            tracing::warn!(%status, "failed to have released objects destroyed");
        }
    }

    fn have_tidied_since(&self, work: u64) {
        if self.tidied.swap(work, Relaxed) != work {
            self.have_tidied();
        }
    }

    fn report(&self, error: u32) {
        if self.recorder.is_within() {
            self.recorder.note_failure(error);
            return;
        }
        let arguments = [self.runtime, error.into()];
        if let Err(status) = call_function(self.set_error, &arguments) {
            tracing::warn!(%status, "failed to report driver error");
        }
    }

    pub(super) fn tell_failure(&self) {
        if let Some(number) = self.recorder.take_failure() {
            self.report(number);
        }
    }

    fn settle_use(&self, resource: &'static Resource, waits: bool) -> Result<bool, Error> {
        let is_followed = resource.usage == usage::STAGING && self.postponed.is_none();
        if !is_followed {
            return self.recorder.settled().settle(resource, waits);
        }
        let posted = resource.posted.load(Relaxed);
        if waits {
            let used = self.recorder.settled_after(posted).submit_uses(resource)?;
            self.recorder.timeline().wait(used);
            return Ok(true);
        }
        if !self.recorder.has_done(posted) {
            return Ok(false);
        }
        let (used, timeline) = (resource.last_use(), self.recorder.timeline());
        if used > timeline.submitted() {
            let submission = self
                .recorder
                .post(|context| context.submit(&[], &[]).map(drop));
            resource.posted.store(submission, Relaxed);
            self.recorder.hand_over();
            return Ok(false);
        }
        Ok(timeline.is_finished(used))
    }

    fn check<T>(&self, done: Result<T, Error>) -> Option<T> {
        done.inspect_err(|error| {
            tracing::error!("driver failed: {error}");
            self.report(result::number(error));
        })
        .ok()
    }

    fn stage(
        &self,
        to: &'static Resource,
        subresource: u32,
        area: Option<Area>,
        from: Contents,
    ) -> Result<(), Error> {
        let staged = Staged::new(self.device, &self.uploads, to, subresource, area, from)?;
        if let Some(staged) = staged {
            let number = self.recorder.post(move |context| context.apply(&staged));
            to.follow_use(number);
        }
        Ok(())
    }

    fn renew(
        &self,
        resource: &'static Resource,
        storage: &'static Storage,
    ) -> Result<&'static Place, Error> {
        storage.renew(self.device, &self.recorder.releases, |place| {
            self.recorder.post_near(place.hint(), move |context| {
                storage.move_to(place);
                context.dirty |= Dirty::users_of(resource);
                Ok(())
            })
        })
    }

    fn write(
        &self,
        to: &'static Resource,
        subresource: u32,
        area: Option<Area>,
        from: Contents,
        flags: u32,
    ) -> Result<(), Error> {
        const KEEPS_ORDER_ITSELF: u32 = 1;
        const DISCARDS: u32 = 2;
        if let Contained::Buffer(storage) = &to.contained
            && storage.latest().mapped().is_some()
        {
            let (start, len) = bytes_of(to, area);
            let is_whole = len == to.len || flags & DISCARDS != 0;
            let place = if is_whole {
                Some(self.renew(to, storage)?)
            } else if flags & KEEPS_ORDER_ITSELF != 0 {
                Some(storage.latest())
            } else {
                None
            };
            if let Some(mapped) = place.and_then(|place| place.mapped()) {
                return write_mapped(mapped + start, from.data, len);
            }
        }
        self.stage(to, subresource, area, from)
    }

    fn fill(&self, to: &'static Resource, contents: Request<Subresource>) -> Result<(), Error> {
        let count = to
            .texture()
            .map_or(1, |texture| texture.level_count * texture.layer_count);
        let parts = contents.read_all(count as usize).map_err(bad_request)?;
        let parts = (0..count).zip(parts.into_iter().map(Contents::from));
        for (subresource, from) in parts {
            match &to.contained {
                Contained::Buffer(storage) => match storage.latest().mapped() {
                    Some(mapped) => write_mapped(mapped, from.data, to.len)?,
                    None => self.stage(to, 0, None, from)?,
                },
                Contained::Texture(texture) if to.usage == usage::STAGING => {
                    fill_linear(texture, subresource, from)?;
                }
                Contained::Texture(_) => self.stage(to, subresource, None, from)?,
            }
        }
        Ok(())
    }
}

#[inline(always)]
pub(super) fn post<W>(owner: Owner, work: W)
where
    W: FnOnce(&mut Context) -> Result<(), Error> + Send + 'static,
{
    if let Some(state) = owner.get() {
        state.recorder.post(work);
    }
}

fn post_using<W, const N: usize>(owner: Owner, used: [&'static Resource; N], work: W)
where
    W: FnOnce(&mut Context) -> Result<(), Error> + Send + 'static,
{
    let Some(state) = owner.get() else {
        return;
    };
    let number = state.recorder.post(work);
    for resource in used {
        resource.follow_use(number);
    }
}

fn post_last<W>(owner: Owner, work: W)
where
    W: FnOnce(&mut Context) -> Result<(), Error> + Send + 'static,
{
    if let Some(state) = owner.get() {
        state.post_last(work);
    }
}

pub(super) fn settle(device: u64) {
    if let Some(state) = Owner::from_raw(device).get() {
        state.settle();
    }
}

fn bad_request(_: NtStatus) -> Error {
    Error::Call(vk::Result::ERROR_INITIALIZATION_FAILED)
}

pub(super) fn make<T: 'static>(
    owner: Owner,
    slot: Slot<T>,
    new: impl FnOnce(&'static Device) -> Result<T, Error>,
) {
    let Some(state) = owner.get() else {
        return;
    };
    let made = new(state.device);
    let failure = made.as_ref().err().map(result::number);
    if let Err(error) = &made {
        tracing::error!("failed to make object: {error}");
    }
    if slot.put(made.ok().map(Box::new)).is_err() {
        state.report(FAILED);
    } else if let Some(number) = failure {
        state.report(number);
    }
}

pub(super) fn throw_away<T: Send + 'static>(
    owner: Owner,
    slot: Slot<T>,
    wrap: fn(Box<T>) -> Garbage,
) {
    if let Some(object) = slot.take() {
        post_last(owner, move |context| {
            context.discard(wrap(object));
            Ok(())
        });
    }
}

fn drop_later<T: Send + 'static>(owner: Owner, slot: Slot<T>) {
    if let Some(object) = slot.take() {
        post_last(owner, move |context| {
            drop(object);
            context.dirty |= Dirty::STATE_OBJECTS;
            Ok(())
        });
    }
}

pub(super) fn object_size(_owner: u64, _request: u64) -> u64 {
    SLOT_LEN
}

pub(super) fn resource_size(_owner: u64, _request: u64) -> u64 {
    SLOT_LEN + CONTROL_LEN
}

fn waiting_len(resource: &Resource) -> u32 {
    const VECTOR: u32 = 16;
    let is_written_by_us = matches!(
        &resource.contained,
        Contained::Buffer(storage) if storage.latest().mapped().is_some()
    );
    u32::try_from(resource.len)
        .ok()
        .filter(|len| is_written_by_us && *len <= LONGEST_CONTENTS && len.is_multiple_of(VECTOR))
        .unwrap_or(0)
}

pub(super) fn destroy_device(owner: Owner) {
    if let Some(state) = owner.take() {
        let DeviceState {
            device,
            recorder,
            uploads,
            context,
            ..
        } = *state;
        crate::schedule::detach(context);
        drop(recorder);
        uploads.into_inner().close(device);
    }
}

pub(super) fn create_resource(
    owner: Owner,
    request: Request<CreateResource>,
    slot: Slot<Resource>,
    runtime: u64,
) {
    let read = read_request(request);
    let is_shown = owner.get().is_some_and(|state| {
        let mut shown = state.shown.lock();
        matches!(std::mem::take(&mut *shown), Showing::Next)
    });
    make(owner, slot, |device| {
        let (asked, size) = read.map_err(bad_request)?;
        tracing::debug!(?asked, ?size, "resource");
        match owner.get() {
            Some(state) if Sharing::concerns(&asked) => {
                state.sharing.create(device, &asked, size, runtime)
            }
            _ => Resource::create(device, &asked, size, is_shown),
        }
    });
    let (Some(state), Some(resource)) = (owner.get(), slot.get()) else {
        return;
    };
    let waiting = User::new(slot.address() + SLOT_LEN);
    if waiting.write(waiting_len(resource)).is_err() {
        state.report(FAILED);
    }
    if let Some(shown) = resource.texture().and_then(|texture| texture.shown) {
        *state.shown.lock() = Showing::Last(shown);
    }
    let contents = read_request(request)
        .ok()
        .and_then(|(asked, _)| Request::<Subresource>::new(asked.contents.0).given());
    if resource.image().is_some() {
        let is_blank = contents.is_none();
        state.recorder.post(move |context| {
            context.welcome(resource, is_blank);
            context.follow(resource);
            if resource.following.is_some() {
                context.submit(&[], &[])?;
            }
            Ok(())
        });
        if resource.following.is_some() {
            drop(state.recorder.settled());
        }
    } else if contents.is_none()
        && resource
            .buffer()
            .is_some_and(|place| place.mapped().is_none())
    {
        state
            .recorder
            .post(|context| context.blank_buffer(resource));
    }
    if let Some(contents) = contents {
        state.check(state.fill(resource, contents));
    }
}

pub(super) fn destroy_resource(owner: Owner, slot: Slot<Resource>) {
    let (Some(state), Some(resource)) = (owner.get(), slot.get()) else {
        return;
    };
    state.sharing.forget(resource);
    let has_others = resource.following.is_some();
    throw_away(owner, slot, Garbage::Resource);
    if has_others {
        drop(state.recorder.settled());
    }
}

pub(super) fn create_shader_view(
    owner: Owner,
    request: Request<CreateView>,
    slot: Slot<ShaderView>,
    _runtime: u64,
) {
    make(owner, slot, |device| {
        let asked = read_view(request).map_err(bad_request)?;
        let resource = resource_of(asked.resource.0)?;
        ShaderView::reading(device, resource, &asked, resource.stride)
    });
    cubin::catch_view(slot);
}

pub(super) fn create_unordered_view(
    owner: Owner,
    request: Request<CreateView>,
    slot: Slot<ShaderView>,
    _runtime: u64,
) {
    make(owner, slot, |device| {
        let asked = read_view(request).map_err(bad_request)?;
        let resource = resource_of(asked.resource.0)?;
        ShaderView::changing(device, resource, &asked, resource.stride)
    });
    cubin::catch_view(slot);
}

pub(super) fn resource_of(handle: u64) -> Result<&'static Resource, Error> {
    Slot::<Resource>::from_raw(handle)
        .get()
        .ok_or(Error::Call(vk::Result::ERROR_INITIALIZATION_FAILED))
}

pub(super) fn destroy_shader_view(owner: Owner, slot: Slot<ShaderView>) {
    throw_away(owner, slot, Garbage::ShaderView);
}

pub(super) fn create_target_view(
    owner: Owner,
    request: Request<CreateView>,
    slot: Slot<TargetView>,
    _runtime: u64,
) {
    make(owner, slot, |device| {
        let asked = read_view(request).map_err(bad_request)?;
        let [level, layer, layers, _] = asked.words;
        TargetView::new(
            device,
            resource_of(asked.resource.0)?,
            asked.format,
            asked.dimension,
            [level, layer, layers],
        )
    });
}

pub(super) fn create_depth_view(
    owner: Owner,
    request: Request<CreateDepthView>,
    slot: Slot<TargetView>,
    _runtime: u64,
) {
    make(owner, slot, |device| {
        let asked = request.read().map_err(bad_request)?;
        TargetView::new(
            device,
            resource_of(asked.resource.0)?,
            asked.format,
            asked.dimension,
            asked.words,
        )
    });
}

pub(super) fn destroy_target_view(owner: Owner, slot: Slot<TargetView>) {
    throw_away(owner, slot, Garbage::TargetView);
}

requests! {
    CreateLayout {
        elements: Address,
        count: u32,
    }
}

pub(super) fn create_layout(
    owner: Owner,
    request: Request<CreateLayout>,
    slot: Slot<InputLayout>,
    _runtime: u64,
) {
    make(owner, slot, |_| {
        let asked = request.read().map_err(bad_request)?;
        let elements = User::<InputElement>::new(asked.elements.0);
        InputLayout::read(elements, asked.count).map_err(bad_request)
    });
}

pub(super) fn destroy_layout(owner: Owner, slot: Slot<InputLayout>) {
    drop_later(owner, slot);
}

pub(super) fn create_blend(
    owner: Owner,
    request: User<BlendRequest>,
    slot: Slot<Blend>,
    _runtime: u64,
) {
    make(owner, slot, |_| {
        request
            .read()
            .map(|asked| Blend::new(&asked))
            .map_err(bad_request)
    });
}

pub(super) fn destroy_blend(owner: Owner, slot: Slot<Blend>) {
    drop_later(owner, slot);
}

pub(super) fn create_depth_state(
    owner: Owner,
    request: User<DepthRequest>,
    slot: Slot<DepthRequest>,
    _runtime: u64,
) {
    make(owner, slot, |_| request.read().map_err(bad_request));
}

pub(super) fn destroy_depth_state(owner: Owner, slot: Slot<DepthRequest>) {
    drop_later(owner, slot);
}

pub(super) fn create_raster(
    owner: Owner,
    request: User<RasterRequest>,
    slot: Slot<RasterRequest>,
    _runtime: u64,
) {
    make(owner, slot, |_| request.read().map_err(bad_request));
}

pub(super) fn destroy_raster(owner: Owner, slot: Slot<RasterRequest>) {
    drop_later(owner, slot);
}

pub(super) fn create_sampler(
    owner: Owner,
    request: User<SamplerRequest>,
    slot: Slot<Sampler>,
    _runtime: u64,
) {
    make(owner, slot, |device| {
        let asked = request.read().map_err(bad_request)?;
        Sampler::new(device, &sampler_key(&asked.words))
    });
}

pub(super) fn destroy_sampler(owner: Owner, slot: Slot<Sampler>) {
    drop_later(owner, slot);
}

fn make_shader(
    owner: Owner,
    code: User<u32>,
    slot: Slot<Shader>,
    interface: Result<Interface, NtStatus>,
    capture: Option<Capture>,
) {
    make(owner, slot, |device| {
        let code = read_code(code).map_err(bad_request)?;
        let interface = interface.map_err(bad_request)?;
        Shader::new(device, code, interface, capture)
    });
}

pub(super) fn shader_size(_owner: u64, _code: u64, _signatures: u64) -> u64 {
    SLOT_LEN
}

pub(super) fn create_shader(
    owner: Owner,
    code: User<u32>,
    slot: Slot<Shader>,
    _runtime: u64,
    signatures: Request<StageSignatures>,
) {
    make_shader(owner, code, slot, stage_interface(signatures), None);
}

pub(super) fn create_compute_shader(
    owner: Owner,
    code: User<u32>,
    slot: Slot<Shader>,
    _runtime: u64,
) {
    make_shader(owner, code, slot, Ok(Interface::default()), None);
}

pub(super) fn create_patch_shader(
    owner: Owner,
    code: User<u32>,
    slot: Slot<Shader>,
    _runtime: u64,
    signatures: Request<TessellationSignatures>,
) {
    make_shader(owner, code, slot, patch_interface(signatures), None);
}

pub(super) fn create_stream_shader(
    owner: Owner,
    request: Request<CreateWithStreams>,
    slot: Slot<Shader>,
    _runtime: u64,
    signatures: Request<StageSignatures>,
) {
    const NONE: u32 = u32::MAX;
    let read = || {
        let asked = request.read()?;
        let capture = Capture {
            streams: read_streams(&asked)?,
            drawn: Some(asked.rasterized).filter(|stream| *stream != NONE),
        };
        Ok::<_, NtStatus>((User::new(asked.code.0), capture))
    };
    match read() {
        Ok((code, capture)) if code.is_null() => {
            make(owner, slot, |_| Ok(Shader::capturing_only(capture)));
        }
        Ok((code, capture)) => {
            make_shader(
                owner,
                code,
                slot,
                stage_interface(signatures),
                Some(capture),
            );
        }
        Err(status) => make(owner, slot, |_| Err(bad_request(status))),
    }
}

pub(super) fn destroy_shader(owner: Owner, slot: Slot<Shader>) {
    if let Some(shader) = slot.get() {
        post_last(owner, move |context| {
            context.forget_pipelines(shader);
            Ok(())
        });
    }
    throw_away(owner, slot, Garbage::Shader);
}

fn replace<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let has_changed = *slot != value;
    *slot = value;
    has_changed
}

#[inline(always)]
fn bind_listed<T: Copy + Send + 'static>(
    owner: Owner,
    items: impl ExactSizeIterator<Item = T>,
    change: impl FnOnce(&mut Bound, &[T]) -> Dirty + Send + 'static,
) {
    if let Some(state) = owner.get() {
        state.recorder.post_listed(items, move |context, items| {
            let changed = change(&mut context.bound, items);
            context.dirty |= changed;
            Ok(())
        });
    }
}

#[inline(always)]
fn bind(owner: Owner, change: impl FnOnce(&mut Bound) -> Dirty + Send + 'static) {
    post(owner, move |context| {
        let changed = change(&mut context.bound);
        context.dirty |= changed;
        Ok(())
    });
}

pub(super) fn set_shader<const STAGE: usize>(owner: Owner, slot: Slot<Shader>) {
    let shader = slot.get();
    bind(owner, move |bound| {
        let has_changed = exchange(&mut bound.stages[STAGE].shader, shader);
        { Dirty::SHADERS.and(Dirty::set(STAGES[STAGE])) }.when(has_changed)
    });
}

pub(super) fn set_shader_with_classes<const STAGE: usize>(
    owner: Owner,
    slot: Slot<Shader>,
    _count: u32,
    _indices: u64,
    _data: u64,
) {
    set_shader::<STAGE>(owner, slot);
}

pub(super) fn set_resources<const STAGE: usize>(
    owner: Owner,
    first: u32,
    count: u32,
    views: Handles,
) {
    let dirty = Dirty::views(STAGES[STAGE]);
    let views = Slot::<ShaderView>::read_all(views, RESOURCES.min(count as usize));
    bind_listed(owner, views, move |bound, views| {
        for view in views.iter().flatten() {
            dirty.follows(view.resource);
        }
        dirty.when(put(&mut bound.stages[STAGE].resources, first, views))
    });
}

pub(super) fn set_samplers<const STAGE: usize>(
    owner: Owner,
    first: u32,
    count: u32,
    samplers: Handles,
) {
    let samplers = Slot::<Sampler>::read_all(samplers, SAMPLERS.min(count as usize));
    bind_listed(owner, samplers, move |bound, samplers| {
        let has_changed = put(&mut bound.stages[STAGE].samplers, first, samplers);
        Dirty::views(STAGES[STAGE]).when(has_changed)
    });
}

pub(super) fn set_constants<const STAGE: usize>(
    owner: Owner,
    first: u32,
    count: u32,
    buffers: Handles,
    starts: User<u32>,
    lens: User<u32>,
) {
    const VECTOR: u64 = 16;
    let part = |of: User<u32>, index: usize| of.given()?.at(index).read().ok();
    let buffers = Slot::<Resource>::read_all(buffers, CONSTANT_BUFFERS.min(count as usize));
    let constants = { buffers.enumerate() }.map(|(index, resource)| {
        let resource = resource?;
        let offset = part(starts, index).map_or(0, |start| u64::from(start) * VECTOR);
        let room = resource.len.saturating_sub(offset);
        let len = part(lens, index).map_or(room, |len| u64::from(len) * VECTOR);
        Some(Constants::Bound {
            resource,
            offset,
            len: len.min(room).min(LONGEST_CONSTANTS),
        })
    });
    let dirty = Dirty::constants(STAGES[STAGE]);
    bind_listed(owner, constants, move |bound, constants| {
        for constants in constants.iter().flatten() {
            if let Constants::Bound { resource, .. } = constants {
                dirty.follows(resource);
            }
        }
        dirty.when(put(&mut bound.stages[STAGE].constants, first, constants))
    });
}

fn read_counts(counts: User<u32>, count: u32) -> Few<u32> {
    const KEEPS: u32 = u32::MAX;
    (0..count as usize)
        .map(|index| {
            let count = counts.given()?.at(index).read().ok()?;
            (count != KEEPS).then_some(count)
        })
        .collect()
}

pub(super) fn set_unordered(
    owner: Owner,
    first: u32,
    count: u32,
    views: Handles,
    counts: User<u32>,
) {
    let views: Few<_> = Slot::read_all(views, count as usize).collect();
    let counts = read_counts(counts, count);
    post(owner, move |context| {
        for (view, count) in views.iter().zip(counts) {
            set_counter(context, *view, count)?;
        }
        let has_changed = put(&mut context.bound.compute_unordered, first, &views);
        context.dirty |= Dirty::views(Stage::Compute).when(has_changed);
        Ok(())
    });
}

fn set_counter(
    context: &mut Context,
    view: Option<&'static ShaderView>,
    count: Option<u32>,
) -> Result<(), Error> {
    let counter = view.and_then(|view| view.counter.as_ref());
    let (Some(counter), Some(count)) = (counter, count) else {
        return Ok(());
    };
    let buffer = counter.raw;
    context.plain_commands()?;
    context.show_everything()?;
    let commands = context.commands()?;
    unsafe {
        context
            .device
            .raw
            .cmd_update_buffer(commands, buffer, 0, &count.to_le_bytes());
    }
    context.show_everything()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn set_targets(
    owner: Owner,
    targets: Handles,
    count: u32,
    _cleared: u32,
    depth: Slot<TargetView>,
    unordered: Handles,
    counts: User<u32>,
    first_unordered: u32,
    unordered_count: u32,
    _first_changed: u32,
    _changed: u32,
) {
    let mut new = [None; TARGETS];
    for (slot, target) in { new.iter_mut() }.zip(Slot::read_all(targets, count as usize)) {
        *slot = target;
    }
    let depth = depth.get();
    let views: Few<_> = Slot::read_all(unordered, unordered_count as usize).collect();
    let counts = read_counts(counts, unordered_count);
    let Some(state) = owner.get() else {
        return;
    };
    let work = state.recorder.post(move |context| {
        let before = &context.bound.targets;
        let has_same = context.bound.depth.is_same(&depth)
            && before.iter().zip(&new).all(|(a, b)| a.is_same(b));
        if !has_same {
            context.bound.targets = new;
            context.bound.depth = depth;
            context.dirty |= Dirty::TARGETS.and(Dirty::RASTER);
        }
        for (view, count) in views.iter().zip(counts) {
            set_counter(context, *view, count)?;
        }
        if !views.is_empty() || context.bound.has_unordered {
            context.bound.has_unordered = !views.is_empty();
            context.bound.unordered = [None; VIEWS];
            put(&mut context.bound.unordered, first_unordered, &views);
            context.dirty |= Dirty::views(Stage::Pixel);
        }
        Ok(())
    });
    state.have_tidied_since(work);
}

pub(super) fn set_layout(owner: Owner, slot: Slot<InputLayout>) {
    let layout = slot.get();
    bind(owner, move |bound| {
        let has_changed = exchange(&mut bound.layout, layout);
        Dirty::INPUT.when(has_changed)
    });
}

pub(super) fn set_vertices(
    owner: Owner,
    first: u32,
    count: u32,
    buffers: Handles,
    strides: User<u32>,
    offsets: User<u32>,
) {
    let buffers = Slot::<Resource>::read_all(buffers, VERTEX_BUFFERS.min(count as usize));
    let vertices = { buffers.enumerate() }.map(|(index, resource)| {
        let offset = offsets.at(index).read().unwrap_or_default().into();
        (
            resource.map(|resource| VertexBuffer {
                origin: Origin::Resource(resource),
                offset,
            }),
            strides.at(index).read().unwrap_or_default(),
        )
    });
    bind_listed(owner, vertices, move |bound, vertices| {
        let mut dirty = Dirty::NONE;
        for (slot, &(buffer, stride)) in (first as usize..VERTEX_BUFFERS).zip(vertices) {
            if let Some(buffer) = buffer {
                buffer.origin.followed_by(Dirty::VERTICES);
            }
            dirty |= Dirty::VERTICES.when(exchange(&mut bound.vertices[slot], buffer));
            dirty |= Dirty::INPUT.when(replace(&mut bound.strides[slot], stride));
        }
        dirty
    });
}

pub(super) fn set_indices(owner: Owner, buffer: Slot<Resource>, format: u32, offset: u32) {
    const R16_UINT: u32 = 57;
    let indices = buffer.get().map(|resource| IndexBuffer {
        origin: Origin::Resource(resource),
        offset: offset.into(),
        kind: if format == R16_UINT {
            vk::IndexType::UINT16
        } else {
            vk::IndexType::UINT32
        },
    });
    bind(owner, move |bound| {
        if let Some(indices) = indices {
            indices.origin.followed_by(Dirty::INDICES);
        }
        let has_changed = exchange(&mut bound.indices, indices);
        Dirty::INDICES.when(has_changed)
    });
}

pub(super) fn set_topology(owner: Owner, topology: u32) {
    bind(owner, move |bound| {
        Dirty::TOPOLOGY.when(replace(&mut bound.topology, topology))
    });
}

pub(super) fn set_viewports(owner: Owner, count: u32, _cleared: u32, viewports: User<[f32; 6]>) {
    let viewports = (0..VIEWPORTS.min(count as usize)).map(|index| {
        let viewport = viewports.at(index).read().unwrap_or_default();
        let [x, y, width, height, min_depth, max_depth] = viewport;
        vk::Viewport {
            x,
            y,
            width,
            height,
            min_depth,
            max_depth,
        }
    });
    bind_listed(owner, viewports, move |bound, viewports| {
        let edges = |of: &vk::Viewport| {
            let size = [of.width, of.height];
            ([of.x, of.y], size, [of.min_depth, of.max_depth])
        };
        let known = { &bound.viewports[..bound.viewport_count] }.iter();
        let has_changed = !known.map(edges).eq(viewports.iter().map(edges));
        bound.viewports[..viewports.len()].copy_from_slice(viewports);
        bound.viewport_count = viewports.len();
        Dirty::VIEWPORTS.when(has_changed)
    });
}

pub(super) fn set_scissors(owner: Owner, count: u32, _cleared: u32, areas: User<[i32; 4]>) {
    let scissors = (0..VIEWPORTS.min(count as usize))
        .map(move |index| area_of(areas.at(index).read().unwrap_or_default()));
    bind_listed(owner, scissors, move |bound, scissors| {
        let known = &mut bound.scissors[..scissors.len()];
        let has_changed = *known != *scissors;
        known.copy_from_slice(scissors);
        Dirty::VIEWPORTS.when(has_changed)
    });
}

pub(super) fn set_blend(owner: Owner, slot: Slot<Blend>, constants: User<[f32; 4]>, mask: u32) {
    let blend = slot.get();
    let constants = constants
        .given()
        .and_then(|constants| constants.read().ok())
        .unwrap_or([1.0; 4]);
    bind(owner, move |bound| {
        let has_new_state = exchange(&mut bound.blend, blend);
        let has_new_constants = replace(&mut bound.blend_constants, constants);
        let has_new_mask = replace(&mut bound.sample_mask, mask);
        { Dirty::BLEND.when(has_new_state || has_new_constants) }
            .and(Dirty::RASTER.when(has_new_mask))
    });
}

pub(super) fn set_depth_state(owner: Owner, slot: Slot<DepthRequest>, reference: u32) {
    let state = slot.get();
    bind(owner, move |bound| {
        let has_new_state = exchange(&mut bound.depth_state, state);
        let has_new_reference = replace(&mut bound.stencil_reference, reference);
        Dirty::DEPTH.when(has_new_state || has_new_reference)
    });
}

pub(super) fn set_raster(owner: Owner, slot: Slot<RasterRequest>) {
    let raster = slot.get();
    bind(owner, move |bound| {
        let has_changed = exchange(&mut bound.raster, raster);
        { Dirty::RASTER.and(Dirty::VIEWPORTS) }.when(has_changed)
    });
}

pub(super) fn set_streams(
    owner: Owner,
    count: u32,
    _cleared: u32,
    buffers: Handles,
    offsets: User<u32>,
) {
    let mut streams = [None; STREAMS];
    let buffers = Slot::<Resource>::read_all(buffers, STREAMS.min(count as usize)).enumerate();
    for (to, (index, resource)) in streams.iter_mut().zip(buffers) {
        const APPENDS: u32 = u32::MAX;
        let offset = offsets
            .given()
            .and_then(|offsets| offsets.at(index).read().ok())
            .filter(|offset| *offset != APPENDS);
        *to = resource.map(|resource| StreamTarget {
            resource,
            offset: offset.unwrap_or_default().into(),
            appends: offset.is_none(),
        });
    }
    bind(owner, move |bound| {
        bound.streams = streams;
        Dirty::STREAMS
    });
}

pub(super) fn set_predicate(owner: Owner, slot: Slot<Query>, skips_when: u32) {
    let predicate = slot.get().map(|query| Predicate {
        query,
        is_inverted: skips_when != 0,
    });
    post(owner, move |context| {
        context.bound.predicate = predicate;
        Ok(())
    });
}

pub(super) fn draw_captured(owner: Owner) {
    post(owner, Context::draw_captured);
}

pub(super) fn draw(owner: Owner, count: u32, first: u32) {
    draw_instanced(owner, count, 1, first, 0);
}

pub(super) fn draw_indexed(owner: Owner, count: u32, first: u32, base: i32) {
    draw_indexed_instanced(owner, count, 1, first, base, 0);
}

pub(super) fn draw_instanced(
    owner: Owner,
    count: u32,
    instances: u32,
    first: u32,
    first_instance: u32,
) {
    post(owner, move |context| {
        context.draw(Drawn::PLAIN, |raw, commands| unsafe {
            raw.cmd_draw(commands, count, instances, first, first_instance);
        })
    });
}

pub(super) fn draw_indexed_instanced(
    owner: Owner,
    count: u32,
    instances: u32,
    first: u32,
    base: i32,
    first_instance: u32,
) {
    post(owner, move |context| {
        context.draw(Drawn::INDEXED, |raw, commands| unsafe {
            raw.cmd_draw_indexed(commands, count, instances, first, base, first_instance);
        })
    });
}

pub(super) fn draw_indirect<const IS_INDEXED: bool>(
    owner: Owner,
    arguments: Slot<Resource>,
    offset: u32,
) {
    if let Some(arguments) = arguments.get() {
        post(owner, move |context| {
            context.draw_indirect(IS_INDEXED, arguments, offset.into())
        });
    }
}

pub(super) fn dispatch(owner: Owner, x: u32, y: u32, z: u32) {
    if x == 0
        && let Some(launches) = cubin::take(y, z)
    {
        return post(owner, move |context| cubin::launch_in(context, launches));
    }
    post(owner, move |context| {
        context.dispatch(None, |raw, commands| unsafe {
            raw.cmd_dispatch(commands, x, y, z)
        })
    });
}

pub(super) fn dispatch_indirect(owner: Owner, arguments: Slot<Resource>, offset: u32) {
    let Some(arguments) = arguments.get() else {
        return;
    };
    post(owner, move |context| {
        let Some(place) = arguments.buffer() else {
            return Ok(());
        };
        context.dispatch(Some(arguments), |raw, commands| unsafe {
            raw.cmd_dispatch_indirect(commands, place.raw, place.offset + u64::from(offset));
        })
    });
}

pub(super) fn clear_target(owner: Owner, slot: Slot<TargetView>, color: User<[f32; 4]>) {
    let (Some(target), Ok(color)) = (slot.get(), color.read()) else {
        return;
    };
    post(owner, move |context| {
        context.clear_target(Clear {
            target,
            value: vk::ClearValue {
                color: target.numbers.clear_color(color),
            },
            aspects: vk::ImageAspectFlags::COLOR,
        })
    });
}

pub(super) fn clear_depth(
    owner: Owner,
    slot: Slot<TargetView>,
    flags: u32,
    depth: u32,
    stencil: u32,
) {
    const DEPTH: u32 = 1;
    const STENCIL: u32 = 2;
    let Some(target) = slot.get() else {
        return;
    };
    let mut aspects = vk::ImageAspectFlags::empty();
    if flags & DEPTH != 0 {
        aspects |= vk::ImageAspectFlags::DEPTH;
    }
    if flags & STENCIL != 0 {
        aspects |= vk::ImageAspectFlags::STENCIL;
    }
    let aspects = aspects & target.aspects;
    if aspects.is_empty() {
        return;
    }
    post(owner, move |context| {
        context.clear_target(Clear {
            target,
            value: vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: f32::from_bits(depth).clamp(0.0, 1.0),
                    stencil: stencil & 0xff,
                },
            },
            aspects,
        })
    });
}

pub(super) fn clear_view(
    owner: Owner,
    kind: u32,
    view: u64,
    color: User<[f32; 4]>,
    areas: User<[i32; 4]>,
    count: u32,
) {
    const TARGET: u32 = 2;
    const DEPTH: u32 = 3;
    const UNORDERED: u32 = 12;
    let Ok(color) = color.read() else {
        return;
    };
    let parts: SmallVec<[vk::Rect2D; 4]> = (0..count as usize)
        .filter_map(|index| areas.given()?.at(index).read().ok())
        .map(area_of)
        .collect();
    match kind {
        TARGET | DEPTH => {
            let Some(target) = Slot::<TargetView>::from_raw(view).get() else {
                return;
            };
            let clear = if kind == TARGET {
                Clear {
                    target,
                    value: vk::ClearValue {
                        color: target.numbers.clear_color(color),
                    },
                    aspects: vk::ImageAspectFlags::COLOR,
                }
            } else {
                Clear {
                    target,
                    value: vk::ClearValue {
                        depth_stencil: vk::ClearDepthStencilValue {
                            depth: color[0],
                            stencil: 0,
                        },
                    },
                    aspects: vk::ImageAspectFlags::DEPTH,
                }
            };
            post(owner, move |context| {
                if count == 0 {
                    return context.clear_target(clear);
                }
                let whole = clear.target.extent;
                let parts: SmallVec<[vk::Rect2D; 4]> = parts
                    .into_iter()
                    .filter_map(|part| within(part, whole))
                    .collect();
                if parts.is_empty() {
                    return Ok(());
                }
                context.clear_parts(clear, &parts)
            });
        }
        UNORDERED => {
            if let Some(view) = Slot::<ShaderView>::from_raw(view).get() {
                fill_view(owner, view, ClearValue::Numbers(color));
            }
        }
        kind => tracing::warn!(kind, "unknown view to clear"),
    }
}

fn within(area: vk::Rect2D, whole: vk::Extent2D) -> Option<vk::Rect2D> {
    let room = |start: i32, whole: u32| whole.saturating_sub(start as u32);
    let extent = vk::Extent2D {
        width: area.extent.width.min(room(area.offset.x, whole.width)),
        height: area.extent.height.min(room(area.offset.y, whole.height)),
    };
    (extent.width > 0 && extent.height > 0).then_some(vk::Rect2D { extent, ..area })
}

pub(super) fn clear_unordered(owner: Owner, slot: Slot<ShaderView>, values: User<[u32; 4]>) {
    if let (Some(view), Ok(values)) = (slot.get(), values.read()) {
        fill_view(owner, view, ClearValue::Bits(values));
    }
}

fn fill_view(owner: Owner, view: &'static ShaderView, value: ClearValue) {
    const SCRATCH_LEN: u64 = 0xc000;
    let Some(state) = owner.get() else {
        return;
    };
    let upload = match view.seen {
        Seen::Buffer(_) => state.uploads.lock().take(state.device, SCRATCH_LEN).ok(),
        Seen::Image { .. } => None,
    };
    post(owner, move |context| {
        context.clear_unordered(view, value, upload.as_ref())
    });
}

#[derive(Clone, Copy, Debug)]
struct Mapped {
    data: u64,
    row_len: u32,
    slice_len: u32,
}

impl Mapped {
    fn write(&self, to: u64) -> Result<(), NtStatus> {
        let Self {
            data,
            row_len,
            slice_len,
        } = *self;
        match Width::of_process() {
            Width::Narrow => User::new(to).write([data as u32, row_len, slice_len]),
            Width::Wide => {
                let lens = u64::from(slice_len) << u32::BITS | u64::from(row_len);
                User::new(to).write([data, lens])
            }
        }
    }
}

mod map {
    pub(super) const DISCARD: u32 = 4;
    pub(super) const NO_OVERWRITE: u32 = 5;
}

pub(super) fn map_resource(
    owner: Owner,
    slot: Slot<Resource>,
    subresource: u32,
    how: u32,
    flags: u32,
    to: u64,
) {
    const DOES_NOT_WAIT: u32 = 0x10_0000;
    let (Some(state), Some(resource)) = (owner.get(), slot.get()) else {
        return;
    };
    let Some(storage) = resource.storage() else {
        state.report(FAILED);
        return;
    };
    if resource.usage != usage::DYNAMIC && state.postponed.is_some() {
        drop(state.recorder.settled());
    }
    let place = match how {
        map::DISCARD => match state.check(state.renew(resource, storage)) {
            Some(place) => place,
            None => return,
        },
        map::NO_OVERWRITE => storage.latest(),
        _ => {
            let waits = flags & DOES_NOT_WAIT == 0;
            match state.check(state.settle_use(resource, waits)) {
                Some(true) => storage.latest(),
                Some(false) => {
                    state.report(STILL_DRAWING);
                    return;
                }
                None => return,
            }
        }
    };
    let Some(data) = place.mapped() else {
        state.report(FAILED);
        return;
    };
    let mapped = match resource.texture() {
        Some(texture) => {
            if resource.usage == usage::DYNAMIC {
                state.mapped.lock().push((resource, subresource, place));
            }
            let at = texture.placement(subresource);
            Mapped {
                data: data + at.offset,
                row_len: at.row_len,
                slice_len: at.slice_len,
            }
        }
        None => Mapped {
            data,
            row_len: resource.len as u32,
            slice_len: resource.len as u32,
        },
    };
    if let Err(status) = mapped.write(to) {
        tracing::warn!(%status, "failed to tell of mapped memory");
    }
}

pub(super) fn unmap_resource(owner: Owner, slot: Slot<Resource>, subresource: u32) {
    let (Some(state), Some(resource)) = (owner.get(), slot.get()) else {
        return;
    };
    if resource.usage != usage::DYNAMIC || resource.texture().is_none() {
        return;
    }
    let place = {
        let mut mapped = state.mapped.lock();
        let index = mapped
            .iter()
            .position(|(one, part, _)| std::ptr::eq(*one, resource) && *part == subresource);
        index.map(|index| mapped.swap_remove(index).2)
    };
    if let Some(place) = place {
        state
            .recorder
            .post(move |context| context.upload_linear(resource, subresource, None, place));
    }
}

pub(super) fn is_busy(owner: Owner, slot: Slot<Resource>) -> u32 {
    let (Some(state), Some(resource)) = (owner.get(), slot.get()) else {
        return 0;
    };
    let is_settled = state.settle_use(resource, false);
    state
        .check(is_settled)
        .map_or(0, |settled| u32::from(!settled))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    owner: Owner,
    slot: Slot<Resource>,
    subresource: u32,
    area: User<Area>,
    data: u64,
    row_len: u32,
    slice_len: u32,
    flags: u32,
) {
    let (Some(state), Some(resource)) = (owner.get(), slot.get()) else {
        return;
    };
    let area = area.given().and_then(|area| area.read().ok());
    let from = Contents {
        data,
        row_len,
        slice_len,
    };
    if state.postponed.is_none() || state.recorder.is_within() || waiting_len(resource) == 0 {
        state.check(state.write(resource, subresource, area, from, flags));
        return;
    }
    let (_, len) = bytes_of(resource, area);
    let Some(copied) = state.check(
        User::<u8>::new(data)
            .read_all(len as usize)
            .map_err(bad_request),
    ) else {
        return;
    };
    state.recorder.post_call(move || {
        let from = Contents {
            data: copied.as_ptr() as u64,
            ..from
        };
        if let Some(state) = owner.get() {
            state.check(state.write(resource, subresource, area, from, flags));
        }
    });
}

pub(super) fn copy(owner: Owner, to: Slot<Resource>, from: Slot<Resource>) {
    if let (Some(to), Some(from)) = (to.get(), from.get()) {
        post_using(owner, [to, from], move |context| context.copy(to, from));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn copy_region(
    owner: Owner,
    to: Slot<Resource>,
    to_subresource: u32,
    x: u32,
    y: u32,
    z: u32,
    from: Slot<Resource>,
    from_subresource: u32,
    area: User<Area>,
    _flags: u32,
) {
    let (Some(to), Some(from)) = (to.get(), from.get()) else {
        return;
    };
    let area = area.given().and_then(|area| area.read().ok());
    post_using(owner, [to, from], move |context| {
        context.copy_region(to, to_subresource, [x, y, z], from, from_subresource, area)
    });
}

pub(super) fn resolve(
    owner: Owner,
    to: Slot<Resource>,
    to_subresource: u32,
    from: Slot<Resource>,
    from_subresource: u32,
    format: u32,
) {
    let format = Format::color(format).map(|format| format.raw);
    if let (Some(to), Some(from)) = (to.get(), from.get()) {
        post(owner, move |context| {
            context.resolve(to, to_subresource, from, from_subresource, format)
        });
    }
}

pub(super) fn make_levels(owner: Owner, slot: Slot<ShaderView>) {
    let Some(view) = slot.get() else {
        return;
    };
    post(owner, move |context| match view.resource.texture() {
        Some(texture) => {
            let range = vk::ImageSubresourceRange {
                aspect_mask: texture.format.aspects(),
                base_mip_level: 0,
                level_count: texture.level_count,
                base_array_layer: 0,
                layer_count: texture.layer_count,
            };
            context.make_levels(view.resource, range)
        }
        None => Ok(()),
    });
}

pub(super) fn copy_count(owner: Owner, to: Slot<Resource>, offset: u32, view: Slot<ShaderView>) {
    let counter = view.get().and_then(|view| view.counter.as_ref());
    if let (Some(to), Some(counter)) = (to.get(), counter) {
        post_using(owner, [to], move |context| {
            context.copy_count(to, offset.into(), counter)
        });
    }
}

pub(super) fn create_query(owner: Owner, request: User<u32>, slot: Slot<Query>, _runtime: u64) {
    make(owner, slot, |device| {
        Query::new(device, request.read().map_err(bad_request)?)
    });
}

pub(super) fn destroy_query(owner: Owner, slot: Slot<Query>) {
    if let Some(query) = slot.get() {
        post(owner, move |context| {
            context.deactivate(query);
            Ok(())
        });
    }
    throw_away(owner, slot, Garbage::Query);
}

pub(super) fn begin_query(owner: Owner, slot: Slot<Query>) {
    if let Some(query) = slot.get() {
        post(owner, move |context| {
            query.begin(context);
            Ok(())
        });
    }
}

pub(super) fn end_query(owner: Owner, slot: Slot<Query>) {
    if let Some(query) = slot.get() {
        query.note_end();
        post(owner, move |context| query.end(context));
    }
}

pub(super) fn query_data(owner: Owner, slot: Slot<Query>, to: u64, len: u32, flags: u32) {
    const DOES_NOT_FLUSH: u32 = 1;
    let (Some(state), Some(query)) = (owner.get(), slot.get()) else {
        return;
    };
    let Some(answer) = state.check(query.answer(state.device, state.recorder.timeline())) else {
        return;
    };
    match answer {
        Some(bytes) => {
            if to != 0 {
                let len = bytes.len().min(len as usize);
                let _ = copy_out(to, &bytes[..len]);
            }
        }
        None => {
            if flags & DOES_NOT_FLUSH == 0 && query.needs_flush() {
                flush(owner, 0, 0);
            }
            state.report(STILL_DRAWING);
        }
    }
}

pub(super) fn acquire(_owner: Owner, _resource: u64, _token: u64) {}

pub(super) fn release(owner: Owner, _resource: u64, _token: u64) {
    if let Some(state) = owner.get() {
        state.hand_over_all();
    }
}

pub(super) fn flush(owner: Owner, _engines: u32, _flags: u32) -> u32 {
    let Some(state) = owner.get() else {
        return 0;
    };
    state
        .recorder
        .post(|context| context.submit(&[], &[]).map(drop));
    state.recorder.hand_over();
    if state.sharing.is_used() {
        state.hand_over_all();
    }
    state.tell_failure();
    state.have_tidied();
    1
}

pub(super) fn format_support(owner: Owner, format: u32, to: User<u32>) {
    if let Some(state) = owner.get() {
        let _ = to.write(state.device.gpu.format_support(format));
    }
}

pub(super) fn sample_quality(owner: Owner, format: u32, samples: u32, _flags: u32, to: User<u32>) {
    if let Some(state) = owner.get() {
        let is_supported = state.device.gpu.takes_samples(format, samples);
        let _ = to.write(u32::from(is_supported));
    }
}

pub(super) fn counter_information(_owner: Owner, to: User<[u32; 3]>) {
    let _ = to.write([0; 3]);
}

pub(super) fn deferred_handle_sizes(_owner: Owner, count: User<u32>, _sizes: u64) {
    let _ = count.write(0);
}

mod private {
    pub(super) const SHOW_NEXT: u32 = 6;
    pub(super) const TELL_SHOWN: u32 = 7;
    pub(super) const TAKES_MEMORY: u32 = 8;
    pub(super) const FINISH: u32 = 0x1d;
    pub(super) const ABILITIES: u32 = 0x23;
}

pub(in crate::driver) fn private_request(device: u64, request: u64) -> u32 {
    const SHOWN_AT: u64 = 0x8;
    const TAKES_MEMORY_AT: u64 = 0x24;
    const NOT_AVAILABLE: u32 = 0x8876_0886;
    let Some(state) = Owner::from_raw(device).get() else {
        return FAILED;
    };
    state.settle();
    let done = User::<u32>::new(request).read().and_then(|kind| {
        match kind {
            private::SHOW_NEXT => *state.shown.lock() = Showing::Next,
            private::TELL_SHOWN => {
                let Showing::Last(shown) = *state.shown.lock() else {
                    return Err(NtStatus::NOT_FOUND);
                };
                state.finish();
                let told = Record::default().pointer(shown.address).word(shown.row_len);
                copy_out(request + SHOWN_AT, told.bytes())?;
            }
            private::TAKES_MEMORY => User::new(request + TAKES_MEMORY_AT).write(0_u32)?,
            private::FINISH => state.finish(),
            private::ABILITIES => User::new(request + SHOWN_AT).write(0_u64)?,
            _ => {
                tracing::debug!(kind, "private request");
                return Err(NtStatus::NOT_SUPPORTED);
            }
        }
        Ok(())
    });
    if done.is_err() {
        state.report(NOT_AVAILABLE);
        return NOT_AVAILABLE;
    }
    0
}

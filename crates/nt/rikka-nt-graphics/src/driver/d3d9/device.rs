use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use rikka_nt_abi::NtStatus;
use rikka_nt_bias::Biased;
use rikka_nt_kernel::subsystem::{
    Argument as _, CONTROL_LEN, Postponed, Width, allocate_static, driver_functions,
    postponing_functions,
};
use rikka_sync::Mutex;

use super::lock::Lock;
use super::order::order;
use super::pipeline::{Pipeline, STREAMS};
use super::present::Presenter;
use super::{calls, decoder, function_table, lock, present, processor, result, transfer};
use crate::driver::fields::{Fields, write_pointer, write_table};
use crate::driver::immediate::recorder::Recorder;
use crate::driver::immediate::window::Lead;
use crate::driver::slot::{SLOT_LEN, Slot};
use crate::gpu::{Device, Error, Uploads};

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Loose {
    pub(super) streams: [Option<(u64, u32)>; STREAMS],
    pub(super) indices: Option<(u64, u32)>,
}

impl Loose {
    pub(super) fn has_vertices(&self) -> bool {
        self.streams.iter().any(Option::is_some)
    }
}

pub(super) struct DeviceState {
    pub(super) device: &'static Device,
    pub(super) recorder: Recorder<Pipeline>,
    pub(super) uploads: Mutex<Uploads>,
    pub(super) locks: Mutex<Vec<Lock>>,
    pub(super) loose: Biased<Loose>,
    pub(super) lead: Arc<Lead>,
    pub(super) presenter: Presenter,
    postponed: Option<Postponed>,
    has_program_buffers: AtomicBool,
}

pub(super) type Owner = Slot<DeviceState>;

impl DeviceState {
    #[inline(always)]
    pub(super) fn post<W>(&self, work: W) -> u64
    where
        W: FnOnce(&mut Pipeline) -> Result<(), Error> + Send + 'static,
    {
        self.recorder.post(work)
    }

    pub(super) fn settle_calls(&self) {
        let Some(postponed) = &self.postponed else {
            return;
        };
        self.recorder.post_calls(postponed);
        self.allow_waiting();
    }

    pub(super) fn note_program_buffer(&self) {
        self.has_program_buffers.store(true, Ordering::Relaxed);
        self.allow_waiting();
    }

    pub(super) fn allow_waiting(&self) {
        if let Some(postponed) = &self.postponed {
            let loose = self.loose.lock();
            let has_loose = loose.has_vertices() || loose.indices.is_some();
            postponed.allow(!has_loose && !self.has_program_buffers.load(Ordering::Relaxed));
        }
    }
}

fn settle(device: u64) {
    if let Some(state) = Owner::from_raw(device).get() {
        state.settle_calls();
    }
}

pub(super) fn answer(done: Result<(), Error>) -> u32 {
    result::made(done)
}

pub(super) fn unreadable(_: NtStatus) -> Error {
    Error::Call(rikka_vulkan::vk::Result::ERROR_INITIALIZATION_FAILED)
}

pub(super) fn create(_adapter: u64, request: u64) -> u32 {
    const FUNCTIONS_AFTER: usize = 3;
    let done = || {
        let mut asked = Fields::new(request);
        let handle_at = asked.skip_pointer();
        let runtime = Fields::new(handle_at).pointer()?;
        let [interface, version] = asked.words()?;
        tracing::debug!(interface, version, "device of Direct3D 9");
        let callbacks = asked.pointer()?;
        for _ in 0..FUNCTIONS_AFTER {
            asked.pointer()?;
            asked.word()?;
        }
        let functions_at = asked.pointer()?;
        let device = Device::current().ok_or(NtStatus::NOT_FOUND)?;
        let recorder = Recorder::new(device, Pipeline::new).map_err(|error| {
            tracing::error!("failed to start recording thread: {error}");
            NtStatus::NO_MEMORY
        })?;
        const WORDS: usize = ((SLOT_LEN + CONTROL_LEN) / 8) as usize;
        let handle = allocate_static(&[0; WORDS])?;
        let state = DeviceState {
            device,
            uploads: Mutex::new(Uploads::new(recorder.timeline().clone())),
            recorder,
            locks: Mutex::default(),
            loose: Biased::new(Loose::default()),
            lead: Arc::default(),
            presenter: Presenter::new(runtime, callbacks)?,
            postponed: match Width::of_process() {
                Width::Narrow => Some(Postponed::new(handle + SLOT_LEN)?),
                Width::Wide => None,
            },
            has_program_buffers: AtomicBool::new(false),
        };
        write_table(functions_at, functions()?)?;
        Owner::from_raw(handle).put(Some(Box::new(state)))?;
        write_pointer(handle_at, handle)
    };
    result::of(done())
}

pub(super) fn destroy(owner: Owner) -> u32 {
    if let Some(state) = owner.take() {
        let DeviceState {
            device,
            recorder,
            uploads,
            ..
        } = *state;
        drop(recorder);
        uploads.into_inner().close(device);
    }
    result::OK
}

fn functions() -> Result<&'static [u64], NtStatus> {
    static MADE: OnceLock<Result<Vec<u64>, NtStatus>> = OnceLock::new();
    MADE.get_or_init(|| {
        let functions = function_table! {
            SetRenderState => calls::set_render_state,
            UpdateWInfo => calls::set_distances,
            ValidateDevice => calls::validate,
            SetTextureStageState => calls::set_stage_state,
            SetTexture => calls::set_texture,
            SetPixelShader => calls::set_program::<1>,
            SetPixelShaderConst => calls::set_reals::<1>,
            SetStreamSourceUm => calls::set_loose_stream,
            SetIndices => calls::set_indices,
            SetIndicesUm => calls::set_loose_indices,
            DrawPrimitive => calls::draw,
            DrawIndexedPrimitive => calls::draw_indexed,
            DrawRectPatch => calls::four,
            DrawTriPatch => calls::four,
            DrawPrimitive2 => calls::draw_from,
            DrawIndexedPrimitive2 => calls::draw_indexed_from,
            VolBlt => transfer::copy_volume,
            BufBlt => transfer::copy_buffer,
            TexBlt => transfer::copy_texture,
            StateSet => calls::two,
            SetPriority => calls::two,
            Clear => calls::clear,
            UpdatePalette => calls::three,
            SetPalette => calls::two,
            SetVertexShaderConst => calls::set_reals::<0>,
            MultiplyTransform => calls::fixed,
            SetTransform => calls::fixed,
            SetViewport => calls::set_viewport,
            SetZRange => calls::set_depths,
            SetMaterial => calls::fixed,
            SetLight => calls::fixed_with_data,
            CreateLight => calls::fixed,
            DestroyLight => calls::fixed,
            SetClipPlane => calls::set_clip_plane,
            GetInfo => calls::information,
            Lock => lock::lock,
            Unlock => lock::unlock,
            CreateResource => calls::create_resource,
            DestroyResource => calls::destroy_resource,
            SetDisplayMode => present::set_display_mode,
            Present => present::present,
            Flush => calls::flush,
            CreateVertexShaderFunc => calls::create_program,
            DeleteVertexShaderFunc => calls::delete_program,
            SetVertexShaderFunc => calls::set_program::<0>,
            CreateVertexShaderDecl => calls::create_declaration,
            DeleteVertexShaderDecl => calls::delete_declaration,
            SetVertexShaderDecl => calls::set_declaration,
            SetVertexShaderConstI => calls::set_integers::<0>,
            SetVertexShaderConstB => calls::set_conditions::<0>,
            SetScissorRect => calls::set_scissors,
            SetStreamSource => calls::set_stream,
            SetStreamSourceFreq => calls::set_frequency,
            SetConvolutionKernelMono => calls::two,
            ComposeRects => calls::two,
            Blt => transfer::copy,
            ColorFill => transfer::fill_color,
            DepthFill => transfer::fill_depth,
            CreateQuery => calls::create_query,
            DestroyQuery => calls::destroy_query,
            IssueQuery => calls::issue_query,
            GetQueryData => calls::query_data,
            SetRenderTarget => calls::set_target,
            SetDepthStencil => calls::set_depth_target,
            GenerateMipSubLevels => transfer::make_levels,
            SetPixelShaderConstI => calls::set_integers::<1>,
            SetPixelShaderConstB => calls::set_conditions::<1>,
            CreatePixelShader => calls::create_program,
            DeletePixelShader => calls::delete_program,
            CreateDecodeDevice => decoder::create,
            DestroyDecodeDevice => decoder::destroy,
            SetDecodeRenderTarget => decoder::set_target,
            DecodeBeginFrame => decoder::begin,
            DecodeEndFrame => decoder::end,
            DecodeExecute => decoder::take,
            DecodeExtensionExecute => decoder::extension,
            CreateVideoProcessDevice => processor::create,
            DestroyVideoProcessDevice => processor::destroy,
            VideoProcessBeginFrame => calls::two,
            VideoProcessEndFrame => calls::two,
            SetVideoProcessRenderTarget => processor::set_target,
            VideoProcessBlt => processor::blit,
            CreateExtensionDevice => calls::refuse_two,
            DestroyExtensionDevice => calls::two,
            ExtensionExecute => calls::refuse_two,
            CreateOverlay => calls::refuse_two,
            UpdateOverlay => calls::refuse_two,
            FlipOverlay => calls::refuse_two,
            GetOverlayColorControls => calls::refuse_two,
            SetOverlayColorControls => calls::refuse_two,
            DestroyOverlay => calls::two,
            DestroyDevice => destroy,
            QueryResourceResidency => calls::two,
            OpenResource => calls::open_resource,
            GetCaptureAllocationHandle => calls::refuse_two,
            CaptureToSysMem => calls::refuse_two,
            LockAsync => lock::lock_at_once,
            UnlockAsync => lock::unlock_at_once,
            Rename => lock::follow,
            CreateVideoProcessor => calls::refuse_two,
            SetVideoProcessBltState => calls::refuse_two,
            GetVideoProcessBltStatePrivate => calls::refuse_two,
            SetVideoProcessStreamState => calls::refuse_two,
            GetVideoProcessStreamStatePrivate => calls::refuse_two,
            VideoProcessBltHD => calls::refuse_two,
            DestroyVideoProcessor => calls::two,
            CreateAuthenticatedChannel => calls::refuse_two,
            AuthenticatedChannelKeyExchange => calls::refuse_two,
            QueryAuthenticatedChannel => calls::refuse_two,
            ConfigureAuthenticatedChannel => calls::refuse_two,
            DestroyAuthenticatedChannel => calls::two,
            CreateCryptoSession => calls::refuse_two,
            CryptoSessionKeyExchange => calls::refuse_two,
            DestroyCryptoSession => calls::two,
            EncryptionBlt => calls::refuse_two,
            GetPitch => calls::refuse_two,
            StartSessionKeyRefresh => calls::refuse_two,
            FinishSessionKeyRefresh => calls::refuse_two,
            GetEncryptionBltKey => calls::refuse_two,
            DecryptionBlt => calls::refuse_two,
            ResolveSharedResource => calls::two,
        };
        match Width::of_process() {
            Width::Narrow => postponing_functions(functions, order, settle),
            Width::Wide => driver_functions(functions),
        }
    })
    .as_deref()
    .map_err(|status| *status)
}

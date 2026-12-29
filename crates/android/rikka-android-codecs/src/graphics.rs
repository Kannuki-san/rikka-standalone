use std::sync::{Arc, OnceLock, Weak};

use rikka_android_types::HardwareBuffer;
use rikka_gpu::{Gpu, VideoDeviceHandles, VideoFormat};
use rikka_sync::Mutex;
use rikka_video::{GpuStreamDecoder, LiveCodec};

use crate::kinds::{KINDS, Kind};

const NAME: &str = "rikka-android";

/// A device that decodes.
#[derive(Clone, Debug)]
pub struct Graphics {
    pub(crate) gpu: Gpu,
    pub(crate) handles: VideoDeviceHandles,
}

/// Finds the graphics processor, which is only held while something decodes.
#[derive(Debug, Default)]
pub struct Machine {
    used: Mutex<Weak<Graphics>>,
    decoded: OnceLock<Vec<LiveCodec>>,
}

impl Machine {
    pub(crate) fn graphics(&self) -> Result<Arc<Graphics>, rikka_gpu::Error> {
        let mut used = self.used.lock();
        if let Some(graphics) = used.upgrade() {
            return Ok(graphics);
        }
        let gpu = Gpu::builder().app_name(NAME).video_decode().build()?;
        let handles = gpu
            .video_device()
            .ok_or_else(|| rikka_gpu::Error::Unsupported("device decodes no video".into()))?;
        let graphics = Arc::new(Graphics { gpu, handles });
        *used = Arc::downgrade(&graphics);
        Ok(graphics)
    }

    pub(crate) fn kinds(&self) -> impl Iterator<Item = &'static Kind> {
        let decoded = self.decoded.get_or_init(|| match self.graphics() {
            Ok(graphics) => {
                let is_decoded = |codec: &LiveCodec| {
                    GpuStreamDecoder::supports(&graphics.handles, *codec, VideoFormat::default())
                };
                let codecs = KINDS.iter().map(|kind| kind.codec);
                codecs.filter(is_decoded).collect()
            }
            Err(error) => {
                tracing::info!(%error, "video is decoded by the processor");
                Vec::new()
            }
        });
        KINDS.iter().filter(|kind| decoded.contains(&kind.codec))
    }
}

/// Makes images for programs that take pictures instead of showing them.
pub trait Images: Send + Sync + 'static {
    /// Makes an image that the processor can read, in one of Android's formats.
    fn image(&self, width: u32, height: u32, format: i32) -> std::io::Result<HardwareBuffer>;
}

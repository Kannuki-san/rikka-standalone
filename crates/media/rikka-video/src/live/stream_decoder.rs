use rikka_ffmpeg::{CodecContext, Frame, Packet, avcodec, avutil};
use rikka_gpu::{ExternalVideoFrame, VideoDeviceHandles, VideoFormat};
use rikka_video_core::hw::HwDevice;
use rikka_video_core::interop;

use crate::error::{Error, Result, check};
use crate::live::decoder::LiveCodec;
use crate::live::gpu_decoder::open_vulkan;
use crate::live::support;

const HELD_FRAMES: i32 = 8;

/// How the samples of a picture stand for colours, in the code points of
/// ITU-T H.273. 2 is what a stream does not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoColor {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    /// Whether samples use all their values, for a stream that says so.
    pub is_full_range: Option<bool>,
}

/// A picture that lies in the memory of the graphics processor.
#[derive(Debug)]
pub struct StreamFrame {
    /// What the packet it came from was sent with.
    pub stamp: i64,
    pub width: u32,
    pub height: u32,
    pub color: VideoColor,
    /// Whether its samples have ten bits, high in sixteen.
    pub is_deep: bool,
    pub frame: ExternalVideoFrame,
}

/// Decodes a stream on the graphics processor and gives its pictures in the
/// order they are shown in, damaged ones too.
pub struct GpuStreamDecoder {
    codec: CodecContext,
    device: HwDevice,
    packet: Packet,
    frame: Frame,
}

impl GpuStreamDecoder {
    /// Whether the device decodes `codec` with samples stored as `format`.
    #[must_use]
    pub fn supports(handles: &VideoDeviceHandles, codec: LiveCodec, format: VideoFormat) -> bool {
        support::decodes(handles, codec, format)
    }

    pub fn open(codec: LiveCodec, handles: &VideoDeviceHandles) -> Result<Self> {
        let (codec, device, _) = open_vulkan(codec, handles, HELD_FRAMES, |context| unsafe {
            (*context).flags |= avcodec::AV_CODEC_FLAG_OUTPUT_CORRUPT;
        })?;
        Ok(Self {
            codec,
            device,
            packet: Packet::new()?,
            frame: Frame::new()?,
        })
    }

    /// Decodes one access unit. Its picture may come later, with its stamp.
    pub fn decode(&mut self, data: &[u8], stamp: i64) -> Result<Vec<StreamFrame>> {
        let context = self.codec.as_ptr();
        let mut frames = Vec::new();
        loop {
            let sent = self.packet.with_borrowed_data(data, |packet| unsafe {
                packet.place(stamp, stamp, 0, false);
                avcodec::avcodec_send_packet(context, packet.as_mut_ptr())
            });
            let before = frames.len();
            self.receive(&mut frames)?;
            match sent {
                avutil::AVERROR_EAGAIN if frames.len() > before => {}
                sent => {
                    check("avcodec_send_packet", sent)?;
                    return Ok(frames);
                }
            }
        }
    }

    /// Gives all pictures that are still held back. A new stream may follow.
    pub fn finish(&mut self) -> Result<Vec<StreamFrame>> {
        let mut frames = Vec::new();
        let sent = unsafe { avcodec::avcodec_send_packet(self.codec.as_ptr(), std::ptr::null()) };
        check("avcodec_send_packet", sent)?;
        self.receive(&mut frames)?;
        self.flush();
        Ok(frames)
    }

    /// Forgets the stream so far.
    pub fn flush(&mut self) {
        unsafe { avcodec::avcodec_flush_buffers(self.codec.as_ptr()) };
    }

    /// How many pictures the stream holds back so that they come in order.
    #[must_use]
    pub fn delay(&self) -> u32 {
        let held = unsafe { (*self.codec.as_ptr()).has_b_frames };
        u32::try_from(held).unwrap_or(0)
    }

    fn receive(&mut self, frames: &mut Vec<StreamFrame>) -> Result<()> {
        loop {
            let received = unsafe {
                avcodec::avcodec_receive_frame(self.codec.as_ptr(), self.frame.as_mut_ptr())
            };
            if matches!(received, avutil::AVERROR_EAGAIN | avutil::AVERROR_EOF) {
                return Ok(());
            }
            check("avcodec_receive_frame", received)?;
            let frame = std::mem::replace(&mut self.frame, Frame::new()?);
            if frame.format() != avutil::AV_PIX_FMT_VULKAN {
                return Err(Error::Unsupported(
                    "the decoder fell back to software frames".into(),
                ));
            }
            frames.push(self.shown(frame)?);
        }
    }

    fn shown(&self, frame: Frame) -> Result<StreamFrame> {
        let code = |value: i32| u8::try_from(value).unwrap_or(2);
        let color = VideoColor {
            primaries: code(frame.color_primaries()),
            transfer: code(frame.color_trc()),
            matrix: code(frame.colorspace()),
            is_full_range: match frame.color_range() {
                avutil::AVCOL_RANGE_JPEG => Some(true),
                avutil::AVCOL_RANGE_MPEG => Some(false),
                _ => None,
            },
        };
        let stamp = unsafe { (*frame.as_ptr()).pts };
        let [width, height] = [frame.width(), frame.height()].map(|side| side.max(0) as u32);
        let frame = interop::to_external(frame, self.device.handles())?;
        let is_deep = frame
            .planes
            .iter()
            .any(|plane| plane.view_format == rikka_gpu::ash::vk::Format::R16_UNORM);
        Ok(StreamFrame {
            stamp,
            width,
            height,
            color,
            is_deep,
            frame,
        })
    }
}

impl std::fmt::Debug for GpuStreamDecoder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GpuStreamDecoder")
            .finish_non_exhaustive()
    }
}

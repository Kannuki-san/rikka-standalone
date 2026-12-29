use rikka_ffmpeg::avcodec::AVCodecContext;
use rikka_ffmpeg::{CodecContext, Frame, Packet, avcodec, avutil};

use crate::error::{Error, Result, check};

pub(crate) unsafe fn refuse_damage(context: *mut AVCodecContext) {
    unsafe {
        (*context).flags = ((*context).flags | avcodec::AV_CODEC_FLAG_LOW_DELAY)
            & !avcodec::AV_CODEC_FLAG_OUTPUT_CORRUPT;
        (*context).err_recognition |= avcodec::AV_EF_CRCCHECK
            | avcodec::AV_EF_BITSTREAM
            | avcodec::AV_EF_BUFFER
            | avcodec::AV_EF_EXPLODE;
        (*context).error_concealment = 0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Damage {
    Refused,
    Shown,
}

pub(crate) struct Exchange {
    codec: CodecContext,
    packet: Packet,
    frame: Frame,
    damage: Damage,
}

impl Exchange {
    pub(crate) fn new(codec: CodecContext, damage: Damage) -> Result<Self> {
        Ok(Self {
            codec,
            packet: Packet::new()?,
            frame: Frame::new()?,
            damage,
        })
    }

    pub(crate) fn codec(&self) -> *mut AVCodecContext {
        self.codec.as_ptr()
    }

    pub(crate) fn decode(
        &mut self,
        data: &[u8],
        stamp: Option<i64>,
        mut each: impl FnMut(&mut Frame) -> Result<()>,
    ) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        loop {
            let context = self.codec.as_ptr();
            let sent = self.packet.with_borrowed_data(data, |packet| unsafe {
                if let Some(stamp) = stamp {
                    packet.place(stamp, stamp, 0, false);
                }
                avcodec::avcodec_send_packet(context, packet.as_mut_ptr())
            });
            let refused = sent == avutil::AVERROR_EAGAIN;
            if !refused {
                check("avcodec_send_packet", sent)?;
            }
            let drained = self.drain(&mut each)?;
            match (refused, drained) {
                (false, _) => return Ok(()),
                (true, 0) => {
                    return Err(Error::Unsupported(
                        "the decoder neither took the packet nor gave a frame".into(),
                    ));
                }
                (true, _) => {}
            }
        }
    }

    pub(crate) fn finish(&mut self, mut each: impl FnMut(&mut Frame) -> Result<()>) -> Result<()> {
        let sent = unsafe { avcodec::avcodec_send_packet(self.codec.as_ptr(), std::ptr::null()) };
        let finished = check("avcodec_send_packet", sent).and_then(|_| self.drain(&mut each));
        self.flush();
        finished.map(drop)
    }

    pub(crate) fn flush(&mut self) {
        unsafe { avcodec::avcodec_flush_buffers(self.codec.as_ptr()) };
    }

    fn drain(&mut self, each: &mut impl FnMut(&mut Frame) -> Result<()>) -> Result<usize> {
        let mut drained = 0;
        loop {
            let received = unsafe {
                avcodec::avcodec_receive_frame(self.codec.as_ptr(), self.frame.as_mut_ptr())
            };
            if received == avutil::AVERROR_EAGAIN || received == avutil::AVERROR_EOF {
                return Ok(drained);
            }
            check("avcodec_receive_frame", received)?;
            if self.damage == Damage::Refused && self.frame.is_damaged() {
                self.frame.unref();
                return Err(Error::Damaged);
            }
            drained += 1;
            each(&mut self.frame)?;
        }
    }
}

pub(crate) fn take_from_device(frame: &mut Frame) -> Result<Frame> {
    if frame.format() != avutil::AV_PIX_FMT_VULKAN {
        return Err(Error::Unsupported(
            "the decoder fell back to software frames".into(),
        ));
    }
    Ok(std::mem::replace(frame, Frame::new()?))
}

use std::collections::VecDeque;
use std::ffi::CStr;
use std::ptr;

use rikka_ffmpeg::avcodec::{self, AV_INPUT_BUFFER_PADDING_SIZE};
use rikka_ffmpeg::avutil::{self, AVRational};
use rikka_ffmpeg::{CodecContext, Error, Frame, Packet, Parser, Unit, check};

use crate::codec::{Codec, Framing};

pub(crate) const SECOND: i64 = 10_000_000;
const MOST_THREADS: usize = 8;

#[derive(Clone, Debug)]
pub(crate) struct Description {
    pub(crate) codec: Codec,
    pub(crate) framing: Framing,
    pub(crate) header: Vec<u8>,
    pub(crate) channels: u32,
    pub(crate) rate: u32,
}

#[derive(Debug)]
enum Piece {
    Unit { unit: Unit, duration: i64 },
    End,
}

#[derive(Debug)]
pub(crate) struct Decoder {
    context: CodecContext,
    parser: Option<Parser>,
    packet: Packet,
    left: VecDeque<Piece>,
}

impl Codec {
    fn library_name(self) -> &'static CStr {
        match self {
            Self::H264 => c"h264",
            Self::Mpeg2 => c"mpeg2video",
            Self::Mpeg1 => c"mpeg1video",
            Self::Hevc => c"hevc",
            Self::Vp9 => c"vp9",
            Self::Av1 => c"libdav1d",
            Self::Mp2 => c"mp2float",
            Self::Ac3 => c"ac3",
            Self::Eac3 => c"eac3",
            Self::Aac => c"aac",
            Self::AacLatm => c"aac_latm",
            Self::AmrNarrow => c"amrnb",
        }
    }
}

impl Decoder {
    pub(crate) fn open(description: &Description, is_prompt: bool) -> Result<Self, Error> {
        rikka_ffmpeg::load_scaling()?;
        let name = description.codec.library_name();
        let codec = unsafe { avcodec::avcodec_find_decoder_by_name(name.as_ptr()) };
        if codec.is_null() {
            return Err(Error::Unsupported(format!("{name:?} is not there")));
        }
        let context = unsafe { CodecContext::for_decoding(codec) }?;
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        unsafe {
            let context = &mut *context.as_ptr();
            context.pkt_timebase = AVRational {
                num: 1,
                den: SECOND as i32,
            };
            context.thread_count = threads.min(MOST_THREADS) as i32;
            context.thread_type = if is_prompt {
                avcodec::FF_THREAD_SLICE
            } else {
                avcodec::FF_THREAD_SLICE | avcodec::FF_THREAD_FRAME
            };
            if is_prompt {
                context.flags |= avcodec::AV_CODEC_FLAG_LOW_DELAY;
            }
            if description.channels > 0 {
                context.sample_rate = description.rate as i32;
                avutil::av_channel_layout_default(
                    &mut context.ch_layout,
                    description.channels as i32,
                );
            }
            let header = &description.header;
            if !header.is_empty() {
                let len = header.len() + AV_INPUT_BUFFER_PADDING_SIZE as usize;
                let data = avutil::av_malloc(len).cast::<u8>();
                if data.is_null() {
                    return Err(Error::Unsupported("there is no memory".to_owned()));
                }
                data.write_bytes(0, len);
                data.copy_from_nonoverlapping(header.as_ptr(), header.len());
                context.extradata = data;
                context.extradata_size = header.len() as i32;
            }
        }
        let status = unsafe { avcodec::avcodec_open2(context.as_ptr(), codec, ptr::null_mut()) };
        check("avcodec_open2", status)?;
        let parser = match description.framing {
            Framing::Whole | Framing::Prefixed => None,
            Framing::Pieces => Some(Parser::for_decoder(&context)?),
        };
        Ok(Self {
            context,
            parser,
            packet: Packet::new()?,
            left: VecDeque::new(),
        })
    }

    pub(crate) fn push(
        &mut self,
        data: Vec<u8>,
        time: Option<i64>,
        duration: i64,
    ) -> Result<(), Error> {
        match &mut self.parser {
            Some(parser) => {
                let units = parser.split(&self.context, &data, time)?;
                self.add(units, 0);
            }
            None => self.add(vec![Unit { data, pts: time }], duration),
        }
        self.feed();
        Ok(())
    }

    fn add(&mut self, units: Vec<Unit>, duration: i64) {
        let pieces = units.into_iter().map(|unit| Piece::Unit { unit, duration });
        self.left.extend(pieces);
    }

    pub(crate) fn finish(&mut self) -> Result<(), Error> {
        if let Some(parser) = &mut self.parser {
            let units = parser.finish(&self.context)?;
            self.add(units, 0);
        }
        self.left.push_back(Piece::End);
        self.feed();
        Ok(())
    }

    pub(crate) fn flush(&mut self) -> Result<(), Error> {
        self.left.clear();
        unsafe { avcodec::avcodec_flush_buffers(self.context.as_ptr()) };
        if self.parser.is_some() {
            self.parser = Some(Parser::for_decoder(&self.context)?);
        }
        Ok(())
    }

    fn feed(&mut self) {
        while let Some(piece) = self.left.front_mut() {
            let status = match piece {
                Piece::Unit { unit, duration } => {
                    let len = unit.data.len();
                    let mut data = std::mem::take(&mut unit.data);
                    data.resize(len + AV_INPUT_BUFFER_PADDING_SIZE as usize, 0);
                    let time = unit.pts.unwrap_or(avutil::AV_NOPTS_VALUE);
                    self.packet
                        .place(time, avutil::AV_NOPTS_VALUE, *duration, false);
                    let context = self.context.as_ptr();
                    let status = self
                        .packet
                        .with_borrowed_data(&data[..len], |packet| unsafe {
                            avcodec::avcodec_send_packet(context, packet.as_mut_ptr())
                        });
                    data.truncate(len);
                    unit.data = data;
                    status
                }
                Piece::End => unsafe {
                    avcodec::avcodec_send_packet(self.context.as_ptr(), ptr::null())
                },
            };
            if status == avutil::AVERROR_EAGAIN {
                return;
            }
            if let Err(error) = check("avcodec_send_packet", status) {
                tracing::debug!(%error, "failed to decode a sample");
            }
            self.left.pop_front();
        }
    }

    pub(crate) fn receive(&mut self) -> Option<Frame> {
        let mut frame = Frame::new().ok()?;
        loop {
            let status = unsafe {
                avcodec::avcodec_receive_frame(self.context.as_ptr(), frame.as_mut_ptr())
            };
            match status {
                0.. => {
                    self.feed();
                    return Some(frame);
                }
                avutil::AVERROR_EAGAIN if self.left.is_empty() => return None,
                avutil::AVERROR_EAGAIN => self.feed(),
                avutil::AVERROR_EOF => {
                    unsafe { avcodec::avcodec_flush_buffers(self.context.as_ptr()) };
                    if self.left.is_empty() {
                        return None;
                    }
                    self.feed();
                }
                _ => {
                    if let Err(error) = check("avcodec_receive_frame", status) {
                        tracing::debug!(%error, "failed to decode");
                    }
                }
            }
        }
    }
}

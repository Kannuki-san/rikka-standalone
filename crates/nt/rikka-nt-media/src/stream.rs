use rikka_ffmpeg::avutil::{
    self, AV_PIX_FMT_YUV420P, AV_PIX_FMT_YUV420P10LE, AV_PIX_FMT_YUVJ420P, AVPixelFormat,
};
use rikka_ffmpeg::{Encoding, Error, Frame, Raster, Sws, avcodec, pixel_format_name};
use rikka_nt_abi::NtStatus;
use rikka_nt_com::{Guid, Outcome};
use rikka_nt_kernel::subsystem::User;

use crate::avc;
use crate::codec::{AAC, Accepted, Class, Codec, Framing, RAW_AAC};
use crate::decoder::{Description, SECOND};
use crate::keys;
use crate::kinds::Kind;
use crate::media::{Attributes, Value, halves, pair};
use crate::picture::{PixelFormat, Planes};
use crate::result::INVALID_TYPE;
use crate::sound::{AacDescription, SampleFormat, aac_configuration, interleave, speakers};

#[derive(Clone, Debug)]
pub(crate) struct Stream {
    pub(crate) description: Description,
    size: Option<(u32, u32)>,
    rate: Option<u64>,
    aspect: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    Picture {
        coded: (u32, u32),
        visible: (u32, u32),
        is_deep: bool,
    },
    Sound {
        channels: u32,
        rate: u32,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Look {
    primaries: u32,
    transfer: u32,
    matrix: u32,
    range: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Picture(PixelFormat),
    Sound(SampleFormat, u32),
}

impl Stream {
    pub(crate) fn read(class: &Class, given: &Attributes) -> Outcome<Self> {
        let is_right = given.identifier(&keys::MAJOR_TYPE) == Some(class.major_type());
        let subtype = given.identifier(&keys::SUBTYPE).filter(|_| is_right);
        let accepted = class
            .accepted
            .iter()
            .find(|accepted| Some(accepted.subtype) == subtype)
            .ok_or(INVALID_TYPE)?;
        let description = if class.is_for_sound() {
            let heard = Heard {
                channels: given.number(&keys::CHANNELS).unwrap_or(0),
                rate: given.number(&keys::SAMPLES_PER_SECOND).unwrap_or(0),
                data: given.bytes(&keys::USER_DATA).unwrap_or_default(),
                payload: given.number(&keys::PAYLOAD_TYPE),
            };
            heard.description(accepted)
        } else {
            Description {
                codec: accepted.codec,
                framing: accepted.framing,
                header: given.bytes(&keys::SEQUENCE_HEADER).unwrap_or_default(),
                channels: 0,
                rate: 0,
            }
        };
        Ok(Self {
            description,
            size: given.long(&keys::FRAME_SIZE).map(halves),
            rate: given.long(&keys::FRAME_RATE),
            aspect: given.long(&keys::PIXEL_ASPECT),
        })
    }

    pub(crate) fn of_kind(class: &Class, given: &Kind) -> Outcome<Self> {
        let accepted = class
            .accepted
            .iter()
            .find(|accepted| accepted.subtype == given.subtype)
            .ok_or(INVALID_TYPE)?;
        if class.is_for_sound() {
            let wave = given.wave().ok_or(INVALID_TYPE)?;
            let heard = Heard {
                channels: wave.channels,
                rate: wave.rate,
                data: wave.extra,
                payload: None,
            };
            return Ok(Self {
                description: heard.description(accepted),
                size: None,
                rate: None,
                aspect: None,
            });
        }
        let pictures = given.pictures().ok_or(INVALID_TYPE)?;
        let header = if accepted.framing == Framing::Prefixed {
            avc::configuration(&pictures.header, pictures.prefix_len).ok_or(INVALID_TYPE)?
        } else {
            pictures.header
        };
        let duration = pictures.duration.clamp(0, SECOND) as u64;
        Ok(Self {
            description: Description {
                codec: accepted.codec,
                framing: accepted.framing,
                header,
                channels: 0,
                rate: 0,
            },
            size: Some(pictures.visible),
            rate: (duration > 0).then_some((SECOND as u64) << 32 | duration),
            aspect: None,
        })
    }

    pub(crate) fn shape(&self) -> Option<Shape> {
        let Description { channels, rate, .. } = self.description;
        if channels > 0 {
            return Some(Shape::Sound { channels, rate });
        }
        self.size.map(|size| Shape::Picture {
            coded: size,
            visible: size,
            is_deep: false,
        })
    }

    pub(crate) fn picture_duration(&self) -> i64 {
        const USUAL: (u32, u32) = (30, 1);
        let (count, seconds) = self.rate.map_or(USUAL, halves);
        if count == 0 {
            return 0;
        }
        SECOND * i64::from(seconds) / i64::from(count)
    }

    pub(crate) fn output(
        &self,
        choice: Choice,
        shape: Option<Shape>,
        look: Look,
    ) -> Vec<(Guid, Value)> {
        let mut values = vec![
            (keys::ALL_INDEPENDENT, Value::Number(1)),
            (keys::FIXED_SIZE, Value::Number(1)),
        ];
        let mut add = |key, value| values.push((key, value));
        match choice {
            Choice::Sound(format, channels) => {
                let Some(Shape::Sound { rate, .. }) = shape else {
                    return Vec::new();
                };
                let block = channels * format.bytes();
                add(keys::MAJOR_TYPE, Value::Identifier(keys::AUDIO));
                add(keys::SUBTYPE, Value::Identifier(choice.subtype()));
                add(keys::CHANNELS, Value::Number(channels));
                add(keys::CHANNEL_MASK, Value::Number(speakers(channels)));
                add(keys::SAMPLES_PER_SECOND, Value::Number(rate));
                add(keys::BLOCK_ALIGNMENT, Value::Number(block));
                add(keys::BYTES_PER_SECOND, Value::Number(block * rate));
                add(keys::BITS_PER_SAMPLE, Value::Number(8 * format.bytes()));
            }
            Choice::Picture(format) => {
                const MIXED: u32 = 7;
                const SQUARE: Value = Value::Long(1 << 32 | 1);
                add(keys::MAJOR_TYPE, Value::Identifier(keys::VIDEO));
                add(keys::SUBTYPE, Value::Identifier(choice.subtype()));
                add(keys::INTERLACE_MODE, Value::Number(MIXED));
                add(keys::PIXEL_ASPECT, self.aspect.map_or(SQUARE, Value::Long));
                if let Some(rate) = self.rate {
                    add(keys::FRAME_RATE, Value::Long(rate));
                }
                if let Some(Shape::Picture { coded, visible, .. }) = shape {
                    let size = (coded.0 as usize, coded.1 as usize);
                    add(keys::FRAME_SIZE, pair(coded.0, coded.1));
                    let stride = format.stride(size.0) as u32;
                    add(keys::DEFAULT_STRIDE, Value::Number(stride));
                    add(keys::SAMPLE_SIZE, Value::Number(format.len(size) as u32));
                    if visible != coded {
                        add(keys::DISPLAY_APERTURE, aperture(visible));
                    }
                }
                let Look {
                    primaries,
                    transfer,
                    matrix,
                    range,
                } = look;
                for (key, value) in [
                    (keys::PRIMARIES, primaries),
                    (keys::TRANSFER_FUNCTION, transfer),
                    (keys::MATRIX, matrix),
                    (keys::NOMINAL_RANGE, range),
                ] {
                    if value != 0 {
                        add(key, Value::Number(value));
                    }
                }
            }
        }
        values
    }
}

fn aperture((width, height): (u32, u32)) -> Value {
    let mut bytes = vec![0; 8];
    bytes.extend(width.to_le_bytes());
    bytes.extend(height.to_le_bytes());
    Value::Bytes(bytes)
}

struct Heard {
    channels: u32,
    rate: u32,
    data: Vec<u8>,
    payload: Option<u32>,
}

impl Heard {
    fn description(self, accepted: &Accepted) -> Description {
        const FOR_TRANSFER: u32 = 1;
        const FOR_BROADCASTS: u32 = 3;
        let Self {
            channels,
            rate,
            data,
            payload: told,
        } = self;
        let mut description = Description {
            codec: accepted.codec,
            framing: accepted.framing,
            header: Vec::new(),
            channels: if channels == 0 { 2 } else { channels },
            rate: if rate == 0 { 48_000 } else { rate },
        };
        if accepted.codec == Codec::AmrNarrow {
            (description.channels, description.rate) = (1, 8000);
            return description;
        }
        let (payload, configuration) = match accepted.subtype {
            RAW_AAC => (0, &data[..]),
            AAC => {
                let read = AacDescription::read(&data);
                (told.unwrap_or(read.payload.into()), read.configuration)
            }
            _ => (FOR_TRANSFER, &[][..]),
        };
        match payload {
            FOR_TRANSFER => description.framing = Framing::Pieces,
            FOR_BROADCASTS => {
                description.codec = Codec::AacLatm;
                description.framing = Framing::Pieces;
            }
            _ if configuration.is_empty() => {
                description.header = aac_configuration(description.rate, description.channels);
            }
            _ => description.header = configuration.to_vec(),
        }
        description
    }
}

impl Choice {
    pub(crate) fn all(class: &Class, shape: Option<Shape>) -> Vec<Self> {
        if class.is_for_sound() {
            let Some(Shape::Sound { channels, .. }) = shape else {
                return Vec::new();
            };
            let mut counts = vec![channels];
            if channels > 2 {
                counts.push(2);
            }
            let with = |channels| {
                [SampleFormat::Float, SampleFormat::Pcm16]
                    .map(|format| Self::Sound(format, channels))
            };
            return counts.into_iter().flat_map(with).collect();
        }
        let mut formats = vec![
            PixelFormat::Nv12,
            PixelFormat::Yv12,
            PixelFormat::I420,
            PixelFormat::Yuy2,
        ];
        if !class.is_registered {
            let is_deep = matches!(shape, Some(Shape::Picture { is_deep: true, .. }));
            formats.insert(usize::from(!is_deep), PixelFormat::P010);
        }
        formats.into_iter().map(Self::Picture).collect()
    }

    pub(crate) fn subtype(self) -> Guid {
        match self {
            Self::Picture(PixelFormat::Nv12) => keys::lettered(b"NV12"),
            Self::Picture(PixelFormat::P010) => keys::lettered(b"P010"),
            Self::Picture(PixelFormat::Yv12) => keys::lettered(b"YV12"),
            Self::Picture(PixelFormat::I420) => keys::lettered(b"IYUV"),
            Self::Picture(PixelFormat::Yuy2) => keys::lettered(b"YUY2"),
            Self::Sound(SampleFormat::Float, _) => keys::numbered(3),
            Self::Sound(SampleFormat::Pcm16, _) => keys::numbered(1),
        }
    }

    pub(crate) fn has_name(self, wanted: &Attributes) -> bool {
        const OTHER_NAME: Guid = keys::lettered(b"I420");
        let subtype = wanted.identifier(&keys::SUBTYPE);
        subtype == Some(self.subtype())
            || self == Self::Picture(PixelFormat::I420) && subtype == Some(OTHER_NAME)
    }

    pub(crate) fn is(self, wanted: &Attributes, shape: Option<Shape>) -> bool {
        if !self.has_name(wanted) {
            return false;
        }
        match (self, shape) {
            (Self::Sound(_, channels), Some(Shape::Sound { rate, .. })) => {
                let is_count = |key, count| wanted.number(key).is_none_or(|given| given == count);
                is_count(&keys::CHANNELS, channels) && is_count(&keys::SAMPLES_PER_SECOND, rate)
            }
            (Self::Picture(_), Some(Shape::Picture { coded, .. })) => {
                let size = wanted.long(&keys::FRAME_SIZE).map(halves);
                size.is_none_or(|size| size == coded)
            }
            _ => true,
        }
    }

    pub(crate) fn len(self, shape: Option<Shape>) -> usize {
        const USUAL: (u32, u32) = (1920, 1088);
        const LONGEST_FRAME: usize = 2048;
        const LEAST_SOUND: usize = 0xc000;
        match self {
            Self::Sound(format, channels) => {
                let len = LONGEST_FRAME * (channels * format.bytes()) as usize;
                len.max(LEAST_SOUND)
            }
            Self::Picture(format) => {
                let coded = match shape {
                    Some(Shape::Picture { coded, .. }) => coded,
                    _ => USUAL,
                };
                format.len((coded.0 as usize, coded.1 as usize))
            }
        }
    }
}

impl Shape {
    pub(crate) fn of_sound(frame: &Frame) -> Option<Self> {
        (frame.samples() > 0).then(|| Self::Sound {
            channels: frame.channels() as u32,
            rate: frame.sample_rate() as u32,
        })
    }

    pub(crate) fn with_room(self, size: (u32, u32)) -> Self {
        match self {
            Self::Picture {
                visible, is_deep, ..
            } => Self::Picture {
                coded: size,
                visible,
                is_deep,
            },
            sound @ Self::Sound { .. } => sound,
        }
    }

    pub(crate) fn of(codec: Codec, frame: &Frame) -> Self {
        if let Some(sound) = Self::of_sound(frame) {
            return sound;
        }
        let block = match codec {
            Codec::H264 | Codec::Mpeg1 | Codec::Mpeg2 => 16,
            Codec::Hevc => 8,
            _ => 2,
        };
        let visible = (frame.width() as u32, frame.height() as u32);
        let round = |len: u32| len.next_multiple_of(block);
        Self::Picture {
            coded: (round(visible.0), round(visible.1)),
            visible,
            is_deep: is_deep(frame.format()),
        }
    }
}

fn is_deep(format: AVPixelFormat) -> bool {
    pixel_format_name(format).ends_with("le")
}

impl Look {
    pub(crate) fn of(frame: &Frame) -> Self {
        let primaries = match frame.color_primaries() {
            1 => 2,
            4 => 3,
            5 => 4,
            6 => 5,
            7 => 6,
            9 => 9,
            11 | 12 => 11,
            _ => 0,
        };
        let transfer = match frame.color_trc() {
            1 | 6 => 5,
            4 => 4,
            5 => 8,
            7 => 6,
            8 => 1,
            13 => 7,
            14 | 15 => 13,
            16 => 15,
            18 => 16,
            _ => 0,
        };
        let matrix = match frame.colorspace() {
            avutil::AVCOL_SPC_BT709 => 1,
            avutil::AVCOL_SPC_BT470BG | avutil::AVCOL_SPC_SMPTE170M => 2,
            avutil::AVCOL_SPC_SMPTE240M => 3,
            avutil::AVCOL_SPC_BT2020_NCL | avutil::AVCOL_SPC_BT2020_CL => 4,
            _ => 0,
        };
        let range = match frame.color_range() {
            avutil::AVCOL_RANGE_JPEG => 1,
            avutil::AVCOL_RANGE_MPEG => 2,
            _ => 0,
        };
        Self {
            primaries,
            transfer,
            matrix,
            range,
        }
    }
}

pub(crate) fn sound_bytes(frame: &Frame, format: SampleFormat, channels: u32) -> Option<Vec<u8>> {
    if frame.format() != avcodec::AV_SAMPLE_FMT_FLTP {
        tracing::warn!(format = frame.format(), "sound of an unknown format");
        return None;
    }
    let planes: Vec<&[f32]> = (0..frame.channels())
        .map(|channel| unsafe {
            let plane = *frame.extended_data().add(channel);
            std::slice::from_raw_parts(plane.cast(), frame.samples())
        })
        .collect();
    Some(interleave(&planes, channels as usize, format))
}

#[derive(Debug)]
pub(crate) struct Painter {
    converter: Sws,
    converted: [Vec<u8>; 3],
}

unsafe fn plane(frame: &Frame, index: usize, rows: usize) -> (&[u8], usize) {
    let stride = frame.linesize()[index].max(0) as usize;
    let data = unsafe { std::slice::from_raw_parts(frame.data()[index], stride * rows) };
    (data, stride)
}

impl Painter {
    pub(crate) fn new() -> Self {
        Self {
            converter: Sws::new(),
            converted: [const { Vec::new() }; 3],
        }
    }

    pub(crate) fn paint(
        &mut self,
        frame: &Frame,
        format: PixelFormat,
        coded: (u32, u32),
        to: User<u8>,
    ) -> Result<(), NtStatus> {
        let size = (frame.width() as usize, frame.height() as usize);
        let half = size.1.div_ceil(2);
        let depth = match frame.format() {
            AV_PIX_FMT_YUV420P | AV_PIX_FMT_YUVJ420P => Some(8),
            AV_PIX_FMT_YUV420P10LE => Some(10),
            _ => None,
        };
        let planes = if let Some(depth) = depth {
            let (luma, luma_stride) = unsafe { plane(frame, 0, size.1) };
            let (blue, chroma_stride) = unsafe { plane(frame, 1, half) };
            let (red, _) = unsafe { plane(frame, 2, half) };
            Planes {
                luma,
                chroma: [blue, red],
                strides: [luma_stride, chroma_stride],
                size,
                depth,
            }
        } else {
            self.convert(frame, size).map_err(|error| {
                tracing::warn!(%error, "failed to convert a picture");
                NtStatus::UNSUCCESSFUL
            })?
        };
        let coded = (coded.0 as usize, coded.1 as usize);
        let planes = Planes {
            size: (size.0.min(coded.0), size.1.min(coded.1)),
            ..planes
        };
        planes.write(format, coded, |at, bytes| {
            to.byte_offset(at).write_all(bytes)
        })
    }

    fn convert(&mut self, frame: &Frame, size: (usize, usize)) -> Result<Planes<'_>, Error> {
        let is_deep = is_deep(frame.format());
        let (format, depth, sample) = if is_deep {
            (AV_PIX_FMT_YUV420P10LE, 10, 2)
        } else {
            (AV_PIX_FMT_YUV420P, 8, 1)
        };
        let (width, height) = (frame.width(), frame.height());
        let raster = |format| Raster {
            width,
            height,
            format,
        };
        self.converter.fit(raster(frame.format()), raster(format))?;
        let encoding = Encoding {
            matrix: match frame.colorspace() {
                avutil::AVCOL_SPC_UNSPECIFIED | avutil::AVCOL_SPC_RGB => avutil::AVCOL_SPC_BT709,
                matrix => matrix,
            },
            full_range: frame.color_range() == avutil::AVCOL_RANGE_JPEG,
        };
        self.converter.describe(encoding, encoding)?;
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        let strides = [size.0 * sample, half.0 * sample];
        let lens = [
            strides[0] * size.1,
            strides[1] * half.1,
            strides[1] * half.1,
        ];
        for (plane, len) in self.converted.iter_mut().zip(lens) {
            plane.resize(len, 0);
        }
        let to = self.converted.each_mut().map(|plane| plane.as_mut_ptr());
        let to_strides = [strides[0] as i32, strides[1] as i32, strides[1] as i32];
        unsafe {
            self.converter.scale(
                (
                    frame.data().as_ptr().cast(),
                    frame.linesize().as_ptr(),
                    height,
                ),
                (to.as_ptr(), to_strides.as_ptr(), height),
            )?;
        }
        let [luma, blue, red] = &self.converted;
        Ok(Planes {
            luma,
            chroma: [blue, red],
            strides,
            size,
            depth,
        })
    }
}

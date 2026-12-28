use rikka_nt_abi::NtStatus;
use rikka_nt_video::{Space, Tuning};
use rikka_sync::Mutex;

use super::device::{Owner, answer};
use super::handle::{Handle, find, keep};
use super::picture::{Place, Shown};
use super::result;
use super::surface::Surface;
use super::video::{Description, FIELD_BY_FIELD, identifier_at};
use crate::driver::fields::{Fields, write_pointer};

#[derive(Debug)]
pub(super) struct ProcessorState {
    is_field_by_field: bool,
    target: Mutex<Option<(&'static Surface, u32)>>,
}

pub(super) fn create(_owner: Owner, request: u64) -> u32 {
    let done = || {
        let mut asked = Fields::new(request);
        let identifier = identifier_at(asked.pointer()?)?;
        Description::read(&mut asked)?;
        asked.words::<2>()?;
        let processor = Box::new(ProcessorState {
            is_field_by_field: identifier == FIELD_BY_FIELD,
            target: Mutex::new(None),
        });
        write_pointer(asked.skip_pointer(), keep(processor))
    };
    result::of(done())
}

pub(super) fn destroy(_owner: Owner, processor: Handle<ProcessorState>) -> u32 {
    drop(processor.take());
    result::OK
}

pub(super) fn set_target(_owner: Owner, request: u64) -> u32 {
    let done = || -> Result<(), NtStatus> {
        let mut asked = Fields::new(request);
        let processor = find::<ProcessorState>(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        let surface = find::<Surface>(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        *processor.target.lock() = Some((surface, asked.word()?));
        Ok(())
    };
    result::of(done())
}

fn real(fixed: u32) -> f32 {
    const ONE: f32 = 65536.0;
    fixed.cast_signed() as f32 / ONE
}

fn space_of(format: u32, surface: &Surface) -> Space {
    const FULL: u32 = 1;
    const LIMITED: u32 = 2;
    const BT709: u32 = 1;
    const BT601: u32 = 2;
    const LIMITS_RGB: u32 = 1 << 1;
    const IS_BT709: u32 = 1 << 2;
    const FULL_YUV: u32 = 2 << 4;
    let (range, matrix) = (format >> 12 & 7, format >> 15 & 7);
    let matrix = match matrix {
        BT709 => IS_BT709,
        BT601 => 0,
        _ => {
            let usual = surface.usual_space();
            let is_large = usual == Space::from_flags(IS_BT709, true);
            if is_large { IS_BT709 } else { 0 }
        }
    };
    let is_yuv = surface.is_yuv();
    let range = match (range, is_yuv) {
        (FULL, true) => FULL_YUV,
        (LIMITED, false) => LIMITS_RGB,
        _ => 0,
    };
    Space::from_flags(matrix | range, is_yuv)
}

struct Sample {
    start: i64,
    end: i64,
    format: u32,
    surface: &'static Surface,
    part: u32,
    source: [i32; 4],
    target: [i32; 4],
    opacity: f32,
}

impl Sample {
    fn read(list: &mut Fields) -> Result<Self, NtStatus> {
        const COLORS: usize = 16;
        let (start, end) = (list.long()?, list.long()?);
        let [format, _] = list.words()?;
        let surface = find(list.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        let part = list.word()?;
        let [source, target] =
            [list.words()?, list.words()?].map(|area| area.map(u32::cast_signed));
        list.words::<COLORS>()?;
        let opacity = real(list.word()?);
        list.finish_long();
        Ok(Self {
            start,
            end,
            format,
            surface,
            part,
            source,
            target,
            opacity,
        })
    }

    fn field(&self, is_field_by_field: bool, time: i64) -> Option<u32> {
        const UPPER_FIRST: u32 = 3;
        const LOWER_FIRST: u32 = 4;
        const ONLY_UPPER: u32 = 5;
        const ONLY_LOWER: u32 = 6;
        let is_late = u32::from(time >= self.start + (self.end - self.start) / 2);
        match self.format & 0xff {
            UPPER_FIRST if is_field_by_field => Some(is_late),
            LOWER_FIRST if is_field_by_field => Some(1 - is_late),
            ONLY_UPPER => Some(0),
            ONLY_LOWER => Some(1),
            _ => None,
        }
    }
}

struct Request {
    time: i64,
    processor: &'static ProcessorState,
    area: [i32; 4],
    background: [u16; 4],
    format: u32,
    tuning: Tuning,
    samples: Vec<Sample>,
}

impl Request {
    fn read(request: u64) -> Result<Self, NtStatus> {
        const FILTERS: usize = 12;
        const MOST_SAMPLES: u32 = 64;
        let mut asked = Fields::new(request);
        let time = asked.long()?;
        let processor = find(asked.pointer()?).ok_or(NtStatus::INVALID_HANDLE)?;
        let area = asked.words()?.map(u32::cast_signed);
        asked.words::<3>()?;
        let [first, second] = asked.words()?;
        let [format, _] = asked.words()?;
        let [brightness, contrast, hue, saturation] = asked.words()?.map(real);
        asked.words::<{ FILTERS + 1 }>()?;
        let list = asked.pointer()?;
        let count = asked.word()?.min(MOST_SAMPLES);
        let mut list = Fields::new(list);
        Ok(Self {
            time,
            processor,
            area,
            background: [first, first >> 16, second, second >> 16].map(|part| part as u16),
            format,
            tuning: Tuning {
                brightness: brightness / 255.0,
                contrast,
                hue,
                saturation,
            },
            samples: (0..count)
                .map(|_| Sample::read(&mut list))
                .collect::<Result<_, _>>()?,
        })
    }
}

fn background(color: [u16; 4], to: &Place) -> [f32; 4] {
    use rikka_nt_video::{Conversion, Depth, Light};
    let [red, blue, bright, _] = color.map(|part| f32::from(part) / f32::from(u16::MAX));
    if to.surface.is_yuv() {
        return [bright, blue, red, 1.0];
    }
    let conversion = Conversion::new(
        (Space::from_flags(0, true), Depth::Eight),
        (to.space, Depth::Eight),
        &Tuning::default(),
        Light::default(),
    );
    let [red, green, blue] = conversion.apply([bright, blue, red]);
    [red, green, blue, 1.0]
}

pub(super) fn blit(owner: Owner, request: u64) -> u32 {
    let (Some(state), Ok(asked)) = (owner.get(), Request::read(request)) else {
        return result::INVALID_ARGUMENT;
    };
    let Some((surface, part)) = *asked.processor.target.lock() else {
        return result::INVALID_ARGUMENT;
    };
    let to = Place {
        surface,
        part,
        space: space_of(asked.format, surface),
    };
    let shown: Vec<_> = asked
        .samples
        .iter()
        .enumerate()
        .map(|(index, sample)| Shown {
            from: Place {
                surface: sample.surface,
                part: sample.part,
                space: space_of(sample.format, sample.surface),
            },
            source: sample.source,
            target: sample.target,
            mirrors: [false; 2],
            opacity: sample.opacity,
            is_over: index > 0,
            field: sample.field(asked.processor.is_field_by_field, asked.time),
            tuning: if index == 0 {
                asked.tuning
            } else {
                Tuning::default()
            },
        })
        .collect();
    let fill = background(asked.background, &to);
    answer(state.show(to, asked.area, Some(fill), &shown))
}

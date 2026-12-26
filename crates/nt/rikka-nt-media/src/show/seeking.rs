use std::sync::Arc;

use rikka_nt_com::{Guid, HResult, Interface, Outcome, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{Long, User};

use super::pin::OutputPin;
use super::source::Reading;
use crate::media::{Held, long};

const ID: Guid = Guid::new("36b73880-c2c8-11cf-8b46-00805f6cef60");
const MEDIA_TIME: Guid = Guid::new("7b785574-8c82-11cf-bc0c-00aa00ac74f6");

const GET_CAPABILITIES: usize = 3;
const CHECK_CAPABILITIES: usize = 4;
const GET_DURATION: usize = 10;
const GET_STOP: usize = 11;
const GET_CURRENT: usize = 12;
const CONVERT: usize = 13;
const SET_POSITIONS: usize = 14;
const GET_POSITIONS: usize = 15;
const GET_AVAILABLE: usize = 16;
const GET_PREROLL: usize = 19;

pub(super) const SEEKING: Interface = Interface {
    id: ID,
    extends: &[],
    methods: || {
        function_table! {
            GetCapabilities => capabilities,
            CheckCapabilities => check_capabilities,
            IsFormatSupported => is_media_time,
            QueryPreferredFormat => media_time,
            GetTimeFormat => media_time,
            IsUsingTimeFormat => is_media_time,
            SetTimeFormat => set_format,
            GetDuration => duration,
            GetStopPosition => stop,
            GetCurrentPosition => current,
            ConvertTimeFormat => convert,
            SetPositions => set_positions,
            GetPositions => positions,
            GetAvailable => available,
            SetRate(1) => set_rate,
            GetRate => rate,
            GetPreroll => preroll,
        }
        .to_vec()
    },
};

enum Knowing {
    Source(Arc<Reading>),
    Before(Held),
}

fn knowing(pin: &OutputPin) -> Outcome<Knowing> {
    match pin.core.work.reading() {
        Some(reading) => Ok(Knowing::Source(reading)),
        None => pin.core.source()?.pin.query(&ID).map(Knowing::Before),
    }
}

fn answer(
    pin: u64,
    method: usize,
    arguments: &[u64],
    own: impl FnOnce(&OutputPin, &Arc<Reading>) -> Outcome,
) -> u32 {
    let done = || {
        let pin = this::<OutputPin>(pin)?;
        match knowing(&pin)? {
            Knowing::Source(reading) => own(&pin, &reading),
            Knowing::Before(before) => before.call(method, arguments),
        }
    };
    status_of(done())
}

const ABILITIES: u32 = 0x1 | 0x2 | 0x4 | 0x10 | 0x20;

fn capabilities(pin: u64, to: User<u32>) -> u32 {
    answer(pin, GET_CAPABILITIES, &[to.address()], |_, _| {
        to.write(ABILITIES)?;
        Ok(HResult::OK)
    })
}

fn check_capabilities(pin: u64, asked: User<u32>) -> u32 {
    answer(pin, CHECK_CAPABILITIES, &[asked.address()], |_, _| {
        let wanted = asked.read()?;
        asked.write(wanted & ABILITIES)?;
        match wanted & ABILITIES {
            0 => Err(HResult::FAILED),
            found if found == wanted => Ok(HResult::OK),
            _ => Ok(HResult::FALSE),
        }
    })
}

fn is_media_time(_pin: u64, format: User<Guid>) -> u32 {
    let done = || {
        Ok(if format.read()? == MEDIA_TIME {
            HResult::OK
        } else {
            HResult::FALSE
        })
    };
    status_of(done())
}

fn media_time(_pin: u64, to: User<Guid>) -> u32 {
    let done = || {
        to.write(MEDIA_TIME)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn set_format(_pin: u64, format: User<Guid>) -> u32 {
    let done = || {
        if format.read()? == MEDIA_TIME {
            Ok(HResult::OK)
        } else {
            Err(HResult::INVALID_ARGUMENT)
        }
    };
    status_of(done())
}

fn duration(pin: u64, to: User<i64>) -> u32 {
    answer(pin, GET_DURATION, &[to.address()], |_, reading| {
        to.write(reading.duration())?;
        Ok(HResult::OK)
    })
}

fn stop(pin: u64, to: User<i64>) -> u32 {
    answer(pin, GET_STOP, &[to.address()], |_, reading| {
        to.write(reading.segment().1)?;
        Ok(HResult::OK)
    })
}

fn current(pin: u64, to: User<i64>) -> u32 {
    answer(pin, GET_CURRENT, &[to.address()], |_, _| {
        Err(HResult::NOT_IMPLEMENTED)
    })
}

fn convert(
    pin: u64,
    to: User<i64>,
    to_format: User<Guid>,
    from: Long,
    from_format: User<Guid>,
) -> u32 {
    let formats = [to_format.address(), from_format.address()];
    let arguments = [
        vec![to.address(), formats[0]],
        long(from.0),
        vec![formats[1]],
    ]
    .concat();
    answer(pin, CONVERT, &arguments, |_, _| {
        for format in [to_format, from_format] {
            if let Some(format) = format.given()
                && format.read()? != MEDIA_TIME
            {
                return Err(HResult::INVALID_ARGUMENT);
            }
        }
        to.write(from.0.cast_signed())?;
        Ok(HResult::OK)
    })
}

fn set_positions(
    pin: u64,
    start: User<i64>,
    start_flags: u32,
    stop: User<i64>,
    stop_flags: u32,
) -> u32 {
    const KIND: u32 = 0x3;
    const ABSOLUTE: u32 = 1;
    const RELATIVE: u32 = 2;
    const AFTER_START: u32 = 3;
    const TELLS_TIME: u32 = 0x8;
    let arguments = [
        start.address(),
        start_flags.into(),
        stop.address(),
        stop_flags.into(),
    ];
    answer(pin, SET_POSITIONS, &arguments, |pin, reading| {
        let (before, end) = reading.segment();
        let new_start = match start_flags & KIND {
            ABSOLUTE => start.read()?,
            RELATIVE => before + start.read()?,
            _ => before,
        };
        let new_stop = match stop_flags & KIND {
            ABSOLUTE => stop.read()?,
            RELATIVE => end + stop.read()?,
            AFTER_START => new_start + stop.read()?,
            _ => end,
        };
        if (start_flags | stop_flags) & KIND != 0 {
            reading.seek(&pin.core, pin.index, (new_start.max(0), new_stop));
        }
        for (flags, to, value) in [
            (start_flags, start, new_start),
            (stop_flags, stop, new_stop),
        ] {
            if flags & TELLS_TIME != 0
                && let Some(to) = to.given()
            {
                to.write(value)?;
            }
        }
        Ok(HResult::OK)
    })
}

fn positions(pin: u64, start: User<i64>, stop: User<i64>) -> u32 {
    let arguments = [start.address(), stop.address()];
    answer(pin, GET_POSITIONS, &arguments, |_, reading| {
        let segment = reading.segment();
        for (to, value) in [(start, segment.0), (stop, segment.1)] {
            if let Some(to) = to.given() {
                to.write(value)?;
            }
        }
        Ok(HResult::OK)
    })
}

fn available(pin: u64, first: User<i64>, last: User<i64>) -> u32 {
    let arguments = [first.address(), last.address()];
    answer(pin, GET_AVAILABLE, &arguments, |_, reading| {
        for (to, value) in [(first, 0), (last, reading.duration())] {
            if let Some(to) = to.given() {
                to.write(value)?;
            }
        }
        Ok(HResult::OK)
    })
}

const USUAL_RATE: f64 = 1.0;

fn set_rate(_pin: u64, rate: Long) -> u32 {
    if f64::from_bits(rate.0) == USUAL_RATE {
        HResult::OK.0
    } else {
        HResult::NOT_IMPLEMENTED.0
    }
}

fn rate(_pin: u64, to: User<u64>) -> u32 {
    let done = || {
        to.write(USUAL_RATE.to_bits())?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn preroll(pin: u64, to: User<i64>) -> u32 {
    answer(pin, GET_PREROLL, &[to.address()], |_, _| {
        to.write(0)?;
        Ok(HResult::OK)
    })
}

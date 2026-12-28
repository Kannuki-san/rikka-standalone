use std::collections::BTreeMap;
use std::sync::Arc;

use rikka_nt_com::{Class, Guid, HResult, Interface, Made, Outcome, hand_out, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, Width};
use rikka_nt_shared::Mutex;
use rikka_nt_win32k::Offered;

use crate::format::{Format, MEMORY, Medium};
use crate::memory;

const DATA_OBJECT: Interface = Interface {
    id: Guid::new("0000010e-0000-0000-c000-000000000046"),
    extends: &[],
    methods: || {
        function_table! {
            GetData => get,
            GetDataHere => get_here,
            QueryGetData => has,
            GetCanonicalFormatEtc => canonical,
            SetData => set,
            EnumFormatEtc => formats,
            DAdvise => advise,
            DUnadvise => unadvise,
            EnumDAdvise => advised,
        }
        .to_vec()
    },
};

const FORMATS: Interface = Interface {
    id: Guid::new("00000103-0000-0000-c000-000000000046"),
    extends: &[],
    methods: || {
        function_table! {
            Next => next,
            Skip => skip,
            Reset => reset,
            Clone => clone,
        }
        .to_vec()
    },
};

const BAD_FORMAT: HResult = HResult(0x8004_0064);
const NO_ADVICE: HResult = HResult(0x8004_0003);
const SAME_FORMAT: HResult = HResult(0x0004_0130);

#[derive(Debug)]
pub(crate) struct Data {
    offered: Arc<Offered>,
    known: Mutex<BTreeMap<u32, Arc<Vec<u8>>>>,
}

impl Class for Data {
    const INTERFACES: &'static [&'static Interface] = &[&DATA_OBJECT];
}

#[derive(Debug)]
struct Formats {
    all: Arc<Vec<Format>>,
    next: Mutex<usize>,
}

impl Class for Formats {
    const INTERFACES: &'static [&'static Interface] = &[&FORMATS];
}

impl Data {
    pub(crate) fn of(offered: Arc<Offered>) -> Outcome<Made> {
        Ok(Made::new(Arc::new(Self {
            offered,
            known: Mutex::default(),
        }))?)
    }

    fn bytes(&self, format: u32) -> Option<Arc<Vec<u8>>> {
        if let Some(known) = self.known.lock().get(&format) {
            return Some(known.clone());
        }
        let bytes = Arc::new(self.offered.read(format)?);
        self.known.lock().insert(format, bytes.clone());
        Some(bytes)
    }

    fn numbers(&self) -> Vec<u32> {
        let mut numbers: Vec<_> = self.offered.formats().collect();
        let known = self.known.lock();
        let others = known.keys().filter(|format| !numbers.contains(format));
        let others: Vec<_> = others.copied().collect();
        numbers.extend(others);
        numbers
    }

    fn check(&self, format: &Format) -> Outcome {
        let is_known = self.numbers().contains(&format.number);
        if is_known && format.is_content() && format.media & MEMORY != 0 {
            Ok(HResult::OK)
        } else {
            Err(BAD_FORMAT)
        }
    }
}

fn get(data: u64, format: u64, medium: u64) -> u32 {
    let done = || {
        let data = this::<Data>(data)?;
        let format = Format::read(format)?;
        data.check(&format)?;
        let bytes = data.bytes(format.number).ok_or(BAD_FORMAT)?;
        let handle = memory::allocate(&bytes)?;
        let made = Medium {
            kind: MEMORY,
            handle,
        };
        made.write(medium)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn get_here(_data: u64, _format: u64, _medium: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn has(data: u64, format: u64) -> u32 {
    let done = || this::<Data>(data)?.check(&Format::read(format)?);
    status_of(done())
}

fn canonical(_data: u64, _format: u64, to: u64) -> u32 {
    let device = Width::of_process().slot(to, 1);
    let done = Width::of_process().write(device, 0);
    status_of(done.map(|()| SAME_FORMAT).map_err(HResult::from))
}

fn set(data: u64, format: u64, medium: u64, is_released: u32) -> u32 {
    let done = || {
        let data = this::<Data>(data)?;
        let format = Format::read(format)?;
        let given = Medium::read(medium)?;
        if given.kind != MEMORY {
            return Err(HResult::NOT_IMPLEMENTED);
        }
        let bytes = Arc::new(memory::read(given.handle)?);
        data.known.lock().insert(format.number, bytes);
        if is_released != 0 {
            memory::release_medium(medium);
        }
        Ok(HResult::OK)
    };
    status_of(done())
}

fn formats(data: u64, direction: u32, to: User<u64>) -> u32 {
    const GET: u32 = 1;
    let done = || {
        if direction != GET {
            return Err(HResult::NOT_IMPLEMENTED);
        }
        let numbers = this::<Data>(data)?.numbers().into_iter();
        let formats = Formats {
            all: Arc::new(numbers.map(|number| Format::new(number, MEMORY)).collect()),
            next: Mutex::new(0),
        };
        hand_out(Arc::new(formats), &FORMATS.id, to)
    };
    status_of(done())
}

fn advise(_data: u64, _format: u64, _flags: u32, _sink: u64, _to: u64) -> u32 {
    NO_ADVICE.0
}

fn unadvise(_data: u64, _connection: u32) -> u32 {
    NO_ADVICE.0
}

fn advised(_data: u64, _to: u64) -> u32 {
    NO_ADVICE.0
}

fn next(formats: u64, count: u32, to: u64, told: User<u32>) -> u32 {
    let done = || {
        let formats = this::<Formats>(formats)?;
        let mut at = formats.next.lock();
        let left = formats.all.iter().skip(*at).take(count as usize);
        let mut given = 0;
        for (format, place) in left.zip(0..) {
            format.write(to + place * Format::len())?;
            given += 1;
        }
        *at += given as usize;
        if let Some(told) = told.given() {
            told.write(given)?;
        }
        Ok(if given == count {
            HResult::OK
        } else {
            HResult::FALSE
        })
    };
    status_of(done())
}

fn skip(formats: u64, count: u32) -> u32 {
    let done = || {
        let formats = this::<Formats>(formats)?;
        let mut at = formats.next.lock();
        *at += count as usize;
        if *at > formats.all.len() {
            *at = formats.all.len();
            return Ok(HResult::FALSE);
        }
        Ok(HResult::OK)
    };
    status_of(done())
}

fn reset(formats: u64) -> u32 {
    let done = || {
        *this::<Formats>(formats)?.next.lock() = 0;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn clone(formats: u64, to: User<u64>) -> u32 {
    let done = || {
        let formats = this::<Formats>(formats)?;
        let another = Formats {
            all: formats.all.clone(),
            next: Mutex::new(*formats.next.lock()),
        };
        hand_out(Arc::new(another), &FORMATS.id, to)
    };
    status_of(done())
}

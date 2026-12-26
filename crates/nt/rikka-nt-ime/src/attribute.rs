use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rikka_nt_com::{Class, Guid, HResult, Interface, Outcome, hand_out, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, Width};

const LEN: usize = 9;

#[derive(Debug)]
pub(crate) struct Attribute {
    pub(crate) id: Guid,
    looks: [u32; LEN],
}

const fn looks(line: u32, is_bold: u32, meaning: u32) -> [u32; LEN] {
    [0, 0, 0, 0, line, is_bold, 0, 0, meaning]
}

const SOLID: u32 = 1;
const DOTTED: u32 = 2;
const INPUT: u32 = 0;
const CHOSEN: u32 = 1;

pub(crate) const ATTRIBUTES: [Attribute; 2] = [
    Attribute {
        id: Guid::new("7d5e5b0c-3a57-4e0e-9d5b-52696b6b6103"),
        looks: looks(DOTTED, 0, INPUT),
    },
    Attribute {
        id: Guid::new("7d5e5b0c-3a57-4e0e-9d5b-52696b6b6104"),
        looks: looks(SOLID, 1, CHOSEN),
    },
];

const INFORMATION: Interface = Interface {
    id: Guid::new("70528852-2f26-4aea-8c96-215150578932"),
    extends: &[],
    methods: || {
        function_table! {
            GetGUID => identifier,
            GetDescription => description,
            GetAttributeInfo => looks_of,
            SetAttributeInfo => set_looks,
            Reset => reset_looks,
        }
        .to_vec()
    },
};

const LIST: Interface = Interface {
    id: Guid::new("7cef04d7-cb75-4e80-a7ab-5f5bc7d332de"),
    extends: &[],
    methods: || {
        function_table! {
            Clone => clone,
            Next => next,
            Reset => reset,
            Skip => skip,
        }
        .to_vec()
    },
};

#[derive(Debug)]
struct Information(usize);

impl Class for Information {
    const INTERFACES: &'static [&'static Interface] = &[&INFORMATION];
}

#[derive(Debug)]
struct List(AtomicUsize);

impl Class for List {
    const INTERFACES: &'static [&'static Interface] = &[&LIST];
}

pub(crate) fn all(to: User<u64>) -> Outcome {
    hand_out(Arc::new(List(AtomicUsize::new(0))), &LIST.id, to)
}

pub(crate) fn find(id: User<Guid>, to: User<u64>) -> Outcome {
    let id = id.read()?;
    let place = ATTRIBUTES.iter().position(|attribute| attribute.id == id);
    let place = place.ok_or(HResult::INVALID_ARGUMENT)?;
    hand_out(Arc::new(Information(place)), &INFORMATION.id, to)
}

fn identifier(information: u64, to: User<Guid>) -> u32 {
    let done = || {
        to.write(ATTRIBUTES[this::<Information>(information)?.0].id)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn description(_information: u64, to: User<u64>) -> u32 {
    let _ = Width::of_process().write(to.address(), 0);
    HResult::NOT_IMPLEMENTED.0
}

fn looks_of(information: u64, to: User<u32>) -> u32 {
    let done = || {
        to.write_all(&ATTRIBUTES[this::<Information>(information)?.0].looks)?;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn set_looks(_information: u64, _looks: u64) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn reset_looks(_information: u64) -> u32 {
    HResult::OK.0
}

fn clone(list: u64, to: User<u64>) -> u32 {
    let done = || {
        let at = this::<List>(list)?.0.load(Ordering::Relaxed);
        hand_out(Arc::new(List(AtomicUsize::new(at))), &LIST.id, to)
    };
    status_of(done())
}

fn next(list: u64, count: u32, to: User<u64>, given: User<u32>) -> u32 {
    let done = || {
        let list = this::<List>(list)?;
        let width = Width::of_process();
        let start = list.0.load(Ordering::Relaxed);
        let end = (start + count as usize).min(ATTRIBUTES.len());
        for (index, place) in (start..end).enumerate() {
            let slot = User::new(width.slot(to.address(), index));
            hand_out(Arc::new(Information(place)), &INFORMATION.id, slot)?;
        }
        list.0.store(end, Ordering::Relaxed);
        if let Some(given) = given.given() {
            given.write((end - start) as u32)?;
        }
        Ok(if end - start == count as usize {
            HResult::OK
        } else {
            HResult::FALSE
        })
    };
    status_of(done())
}

fn reset(list: u64) -> u32 {
    let done = || {
        this::<List>(list)?.0.store(0, Ordering::Relaxed);
        Ok(HResult::OK)
    };
    status_of(done())
}

fn skip(list: u64, count: u32) -> u32 {
    let done = || {
        this::<List>(list)?
            .0
            .fetch_add(count as usize, Ordering::Relaxed);
        Ok(HResult::OK)
    };
    status_of(done())
}

use std::fmt::Debug;
use std::marker::PhantomData;
use std::sync::Arc;

use rikka_nt_com::{Class, Foreign, Guid, HResult, Interface, Outcome, hand_out, status_of, this};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, Width};
use rikka_nt_shared::Mutex;

use crate::kinds::Kind;
use crate::media::Held;

pub(super) trait Item: Debug + Send + Sync + Sized + 'static {
    const LIST: Guid;

    fn give(&self) -> Outcome<u64>;

    fn copied(&self) -> Outcome<Self>;
}

impl Item for Held {
    const LIST: Guid = Guid::new("56a86892-0ad4-11ce-b03a-0020af0ba770");

    fn give(&self) -> Outcome<u64> {
        Ok(Foreign::new(self.address())?.address())
    }

    fn copied(&self) -> Outcome<Self> {
        Self::new(self.address())
    }
}

impl Item for Kind {
    const LIST: Guid = Guid::new("89c31040-846b-11ce-97d3-00aa0055595a");

    fn give(&self) -> Outcome<u64> {
        self.allocated()
    }

    fn copied(&self) -> Outcome<Self> {
        Ok(self.clone())
    }
}

#[derive(Debug)]
struct Listing<T> {
    items: Vec<T>,
    next: Mutex<usize>,
}

struct Methods<T>(PhantomData<T>);

impl<T: Item> Methods<T> {
    const LISTING: Interface = Interface {
        id: T::LIST,
        extends: &[],
        methods: || {
            function_table! {
                Next => next::<T>,
                Skip => skip::<T>,
                Reset => reset::<T>,
                Clone => copy::<T>,
            }
            .to_vec()
        },
    };
}

impl<T: Item> Class for Listing<T> {
    const INTERFACES: &'static [&'static Interface] = &[&Methods::<T>::LISTING];
}

pub(super) fn give<T: Item>(items: Vec<T>, seen: usize, to: User<u64>) -> Outcome {
    let listing = Listing {
        items,
        next: Mutex::new(seen),
    };
    hand_out(Arc::new(listing), &T::LIST, to)
}

fn next<T: Item>(listing: u64, count: u32, to: User<u64>, given: User<u32>) -> u32 {
    let done = || {
        let listing = this::<Listing<T>>(listing)?;
        let width = Width::of_process();
        let first = *listing.next.lock();
        let items = listing.items.iter().skip(first).take(count as usize);
        let mut number = 0;
        for (index, item) in items.enumerate() {
            width.write(width.slot(to.address(), index), item.give()?)?;
            number += 1;
        }
        *listing.next.lock() = first + number;
        if let Some(given) = given.given() {
            given.write(number as u32)?;
        }
        Ok(if number == count as usize {
            HResult::OK
        } else {
            HResult::FALSE
        })
    };
    status_of(done())
}

fn skip<T: Item>(listing: u64, count: u32) -> u32 {
    let done = || {
        let listing = this::<Listing<T>>(listing)?;
        let mut next = listing.next.lock();
        *next += count as usize;
        Ok(if *next <= listing.items.len() {
            HResult::OK
        } else {
            HResult::FALSE
        })
    };
    status_of(done())
}

fn reset<T: Item>(listing: u64) -> u32 {
    let done = || {
        *this::<Listing<T>>(listing)?.next.lock() = 0;
        Ok(HResult::OK)
    };
    status_of(done())
}

fn copy<T: Item>(listing: u64, to: User<u64>) -> u32 {
    let done = || {
        let listing = this::<Listing<T>>(listing)?;
        let items = listing.items.iter().map(T::copied);
        let items = items.collect::<Outcome<Vec<_>>>()?;
        let seen = *listing.next.lock();
        give(items, seen, to)
    };
    status_of(done())
}

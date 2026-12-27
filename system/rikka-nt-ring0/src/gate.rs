use core::ptr;

use crate::dispatcher::{self, Header, kind};
use crate::level::Spin;

const COUNT: usize = 64;
const ALIGNMENT: u64 = 8;

struct Waiter {
    next: *mut Waiter,
    address: u64,
    event: [u64; 3],
}

impl Waiter {
    unsafe fn event(this: *mut Self) -> *mut Header {
        unsafe { (&raw mut (*this).event).cast() }
    }
}

struct Line(*mut Waiter);

unsafe impl Send for Line {}

static GATES: [Spin<Line>; COUNT] = [const { Spin::new(Line(ptr::null_mut())) }; COUNT];

fn gate(address: u64) -> &'static Spin<Line> {
    &GATES[(address / ALIGNMENT) as usize % COUNT]
}

pub(crate) fn wait_while(address: u64, is_blocked: impl FnOnce() -> bool) {
    let mut waiter = Waiter {
        next: ptr::null_mut(),
        address,
        event: [0; 3],
    };
    let this = &raw mut waiter;
    unsafe {
        let event = Waiter::event(this);
        Header::begin(event, kind::NOTIFICATION_EVENT, 0);
        {
            let mut line = gate(address).lock();
            if !is_blocked() {
                return;
            }
            (*this).next = line.0;
            line.0 = this;
        }
        dispatcher::wait_for(event);
    }
}

pub(crate) fn open(address: u64) {
    let mut line = gate(address).lock();
    let mut place = &raw mut line.0;
    unsafe {
        while !(*place).is_null() {
            let waiter = *place;
            if (*waiter).address == address {
                place.write((*waiter).next);
                dispatcher::set_signal(Waiter::event(waiter), 1);
            } else {
                place = &raw mut (*waiter).next;
            }
        }
    }
}

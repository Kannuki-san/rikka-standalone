use core::hint::spin_loop;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use rikka_nt_executive::Tag;

use crate::deferred::{self, Call};
use crate::level::{self, Spin};
use crate::{apic, gate, memory, processor};

const TAG: Tag = Tag(u32::from_le_bytes(*b"Cast"));
const LEVEL: level::Level = 14;

pub(crate) type Routine = unsafe extern "win64" fn(u64) -> u64;

static ROUTINE: AtomicU64 = AtomicU64::new(0);
static ARGUMENT: AtomicU64 = AtomicU64::new(0);
static ARRIVED: AtomicU32 = AtomicU32::new(0);
static LEFT: AtomicU32 = AtomicU32::new(0);
static ONE_AT_A_TIME: Spin<()> = Spin::new(());

fn meet_all() {
    let count = processor::online();
    ARRIVED.fetch_add(1, Ordering::AcqRel);
    while ARRIVED.load(Ordering::Acquire) < count {
        spin_loop();
    }
}

pub(crate) fn on_interrupt() {
    let routine = ROUTINE.load(Ordering::Acquire);
    meet_all();
    unsafe {
        let routine: Routine = core::mem::transmute(routine);
        routine(ARGUMENT.load(Ordering::Acquire));
    }
    LEFT.fetch_add(1, Ordering::AcqRel);
}

pub(crate) unsafe fn call_everywhere(routine: Routine, argument: u64) -> u64 {
    let _only = ONE_AT_A_TIME.lock();
    ROUTINE.store(routine as *const () as u64, Ordering::Release);
    ARGUMENT.store(argument, Ordering::Release);
    ARRIVED.store(0, Ordering::Release);
    LEFT.store(0, Ordering::Release);
    let count = processor::online();
    let before = level::raise(LEVEL);
    if count > 1 {
        apic::interrupt_others(apic::BROADCAST);
    }
    meet_all();
    let result = unsafe { routine(argument) };
    unsafe { level::lower(before) };
    while LEFT.load(Ordering::Acquire) + 1 < count {
        spin_loop();
    }
    result
}

#[repr(C)]
struct Meeting {
    running: AtomicU32,
    count: u32,
    arrived: AtomicU32,
    round: AtomicU32,
}

pub(crate) unsafe fn defer_everywhere(routine: deferred::Routine, context: *mut u8) -> bool {
    let count = processor::online();
    let len = size_of::<Meeting>() + count as usize * size_of::<Call>();
    let Some(made) = memory::take(len, TAG) else {
        return false;
    };
    unsafe {
        let meeting = made.cast::<Meeting>();
        meeting.write(Meeting {
            running: AtomicU32::new(count),
            count,
            arrived: AtomicU32::new(0),
            round: AtomicU32::new(0),
        });
        let calls = meeting.add(1).cast::<Call>().as_ptr();
        let meeting = meeting.as_ptr() as u64;
        for number in 0..count {
            let call = calls.add(number as usize);
            Call::begin(call, routine, context);
            Call::set_target(call, number as u16);
            deferred::queue(call, meeting, meeting);
        }
        let running = &(*made.cast::<Meeting>().as_ptr()).running;
        while running.load(Ordering::Acquire) != 0 {
            gate::wait_while(meeting, || running.load(Ordering::Acquire) != 0);
        }
        deferred::flush();
        memory::give_back(made);
    }
    true
}

pub(crate) unsafe fn note_done(meeting: u64) {
    unsafe {
        let running = &(*(meeting as *const Meeting)).running;
        if running.fetch_sub(1, Ordering::AcqRel) == 1 {
            gate::open(meeting);
        }
    }
}

pub(crate) unsafe fn meet(meeting: u64) -> bool {
    unsafe {
        let meeting = &*(meeting as *const Meeting);
        let round = meeting.round.load(Ordering::Acquire);
        if meeting.arrived.fetch_add(1, Ordering::AcqRel) + 1 == meeting.count {
            meeting.arrived.store(0, Ordering::Release);
            meeting.round.fetch_add(1, Ordering::AcqRel);
            return true;
        }
        while meeting.round.load(Ordering::Acquire) == round {
            spin_loop();
        }
    }
    false
}

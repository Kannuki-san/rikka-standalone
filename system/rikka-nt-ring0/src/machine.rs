use core::arch::asm;
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

use rikka_nt_ring0_abi::{Boot, CALL_PORT, Call, MEMORY_BASE, Mailbox, Service, SystemCall};

use crate::cpu::{Uninterrupted, wait_for_interrupt};
use crate::dispatcher::{self, Header, kind};
use crate::process::{self, Process};
use crate::processor;
use crate::thread::Thread;

const NUMBER_SHIFT: u32 = 24;

static MAILBOXES: AtomicPtr<Mailbox> = AtomicPtr::new(ptr::null_mut());

pub(crate) fn meet(boot: &Boot) {
    let mailboxes = (MEMORY_BASE + boot.mailboxes) as *mut Mailbox;
    MAILBOXES.store(mailboxes, Ordering::Release);
}

fn processor() -> u32 {
    if processor::online() == 0 {
        core::arch::x86_64::__cpuid(1).ebx >> NUMBER_SHIFT
    } else {
        processor::number()
    }
}

pub(crate) fn serve(service: Service, arguments: [u64; 4]) -> Result<u64, u32> {
    let [first, second, third, fourth] = arguments;
    let number = service as u64;
    let answer = exchange(Call::Serve, [number, first, second, third, fourth, 0]);
    match answer.result as u32 {
        0 => Ok(answer.arguments[0]),
        status => Err(status),
    }
}

pub(crate) fn serve_later(service: Service, arguments: [u64; 3], token: u64) {
    let [first, second, third] = arguments;
    let question = [service as u64, first, second, third, token, 0];
    exchange(Call::ServeLater, question);
}

pub(crate) fn serve_waiting(service: Service, arguments: [u64; 3]) -> Result<u64, u32> {
    let mut waiting = SystemCall::default();
    let event = (&raw mut waiting.event).cast::<Header>();
    let token = &raw mut waiting;
    unsafe {
        Header::begin(event, kind::NOTIFICATION_EVENT, 0);
        serve_later(service, arguments, token as u64);
        dispatcher::wait_for(event);
        match (&raw const (*token).status).read_volatile() as u32 {
            0 => Ok((&raw const (*token).result).read_volatile()),
            status => Err(status),
        }
    }
}

pub(crate) fn call_system(index: u64, arguments: u64, token: u64) -> u64 {
    let process = unsafe { Process::id(process::current()) };
    let thread = unsafe { (*Thread::current()).client.thread };
    exchange(Call::System, [index, arguments, token, process, thread, 0]).result
}

pub(crate) fn ask(call: Call, arguments: [u64; 6]) {
    exchange(call, arguments);
}

fn exchange(call: Call, arguments: [u64; 6]) -> Mailbox {
    let question = Mailbox {
        call: call as u64,
        arguments,
        result: 0,
    };
    let _uninterrupted = Uninterrupted::begin();
    let processor = processor();
    unsafe {
        let mailboxes = MAILBOXES.load(Ordering::Acquire);
        let mailbox = mailboxes.add(processor as usize);
        mailbox.write_volatile(question);
        asm!("out dx, eax", in("dx") CALL_PORT, in("eax") processor, options(nostack));
        mailbox.read_volatile()
    }
}

pub(crate) fn rest() -> ! {
    loop {
        unsafe { wait_for_interrupt() };
    }
}

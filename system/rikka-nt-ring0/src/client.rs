use core::ptr::{self, NonNull};
use core::sync::atomic::Ordering;

use rikka_nt_ring0_abi::Service;

use crate::asynchronous::NormalRoutine;
use crate::dispatcher::{self, Semaphore};
use crate::process::{self, Process};
use crate::thread::{self, Thread};
use crate::{asynchronous, machine, object, orders};

pub(crate) unsafe fn hand_over(thread: *mut Thread, number: usize) {
    unsafe {
        (*thread).orders.fetch_or(1 << number, Ordering::AcqRel);
        let _ = Semaphore::release(&raw mut (*thread).orders_count, 1);
    }
}

pub(crate) unsafe fn settle(thread: *mut Thread) -> bool {
    unsafe { Thread::is_of_system(thread) || thread::settle(NonNull::new_unchecked(thread), serve) }
}

unsafe extern "win64" fn serve(thread: *mut u8) {
    let thread = thread.cast::<Thread>();
    loop {
        unsafe {
            let count = (&raw mut (*thread).orders_count).cast();
            dispatcher::wait(&[count], false, ptr::null_mut(), None);
            let orders = (*thread).orders.load(Ordering::Acquire);
            if orders == 0 {
                if Thread::is_terminated(thread) {
                    asynchronous::run_down(thread);
                    thread::exit(Thread::exit_status(thread));
                }
                continue;
            }
            let number = orders.trailing_zeros() as usize;
            (*thread).orders.fetch_and(!(1 << number), Ordering::AcqRel);
            let process = (*thread).process;
            Process::add_user(process);
            orders::perform(number);
            Process::remove_user(process);
        }
    }
}

pub(crate) unsafe fn end(id: u64, status: u32) {
    let Some(thread) = process::known_client(id) else {
        return;
    };
    unsafe {
        let made = thread.as_ptr();
        thread::note_ended(made, status);
        if (*made).is_settled.load(Ordering::Acquire) {
            let _ = Semaphore::release(&raw mut (*made).orders_count, 1);
        } else {
            process::discharge(made);
            dispatcher::set_signal(&raw mut (*made).header, 1);
        }
        object::dereference(thread.cast());
        object::dereference(thread.cast());
    }
}

pub(crate) unsafe fn call_program(
    thread: *mut Thread,
    routine: NormalRoutine,
    arguments: [u64; 3],
) {
    unsafe {
        let id = (*thread).client.thread;
        let routine = routine as *const () as u64;
        let arguments = (&raw const arguments) as u64;
        let _ = machine::serve(Service::CallProgram, [id, routine, arguments, 0]);
    }
}

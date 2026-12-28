use std::cell::Cell;
use std::ffi::CStr;
use std::ptr;
use std::sync::Once;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_android_cpu::on_thread_end;
use rikka_arm64::{Context, Cpu, Op, Stop, decode};

use crate::calls::{Target, Targets};
use crate::foreign::{ADOPTED, BACK, BEGIN, OWN, STAND_IN};
use crate::loader::{child_for, program, translator};
use crate::signals::{self, AlternateStack, Pending};
use crate::{calls, files, memory, syscalls};

const INSTRUCTION_LEN: u64 = 4;
const CACHE_LINE: u64 = 64;
/// How long the stack of a thread for ARM64 is, which the machine only gives
/// memory as far as it is used.
const STACK_LEN: u64 = 8 << 20;
const DETACHED: u32 = 1;

/// What a thread is at, for signals can only be answered in some places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Activity {
    /// Runs instructions, or looks after them.
    Inside,
    /// Runs a function of the machine that instructions have called.
    Outside,
    /// Waits for the kernel.
    Waiting,
}

/// Why instructions do not go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Halted {
    /// Our program begins, with its table at an address.
    Begun(u64),
    /// A call from outside returns.
    Back,
    /// A thread is ready for calls from outside.
    Adopted,
    /// The thread has ended itself.
    Ended,
}

/// What a new thread for ARM64 begins with.
#[derive(Clone, Debug)]
pub(crate) struct Child {
    pub(crate) cpu: Cpu,
    pub(crate) number_place: u64,
}

/// What a thread of the process is for ARM64.
pub(crate) struct Thread {
    pub(crate) context: Box<Context>,
    pub(crate) targets: Targets,
    pub(crate) pending: Pending,
    pub(crate) alternate_stack: AlternateStack,
    /// Where zero is written when the thread ends, for those that wait for that.
    pub(crate) number_place: u64,
    activity: AtomicU32,
    /// Whether the next thread it creates is only kept, for the thread with a
    /// number.
    creates_for: Option<i32>,
    created: Option<Child>,
    /// Where it goes on to end itself, if it began outside.
    ending: Option<Box<Cpu>>,
}

thread_local! {
    static CURRENT: Cell<*mut Thread> = const { Cell::new(ptr::null_mut()) };
}

pub(crate) fn number() -> i32 {
    unsafe { memory::call(libc::SYS_gettid, [0; 6]) as i32 }
}

/// The state of the calling thread, if it has run instructions.
pub(crate) fn current() -> Option<&'static mut Thread> {
    unsafe { CURRENT.get().as_mut() }
}

/// The same, which a thread that has none gets.
fn current_or_new() -> &'static mut Thread {
    if let Some(thread) = current() {
        return thread;
    }
    static WATCHING: Once = Once::new();
    WATCHING.call_once(|| on_thread_end(end_current));
    let number = number();
    let mask = signals::mask();
    let child = child_for(number);
    let mut thread = Box::new(Thread::new(child.cpu));
    thread.number_place = child.number_place;
    if number as u32 == std::process::id() {
        files::first_stack_is_at(thread.cpu().x[Cpu::STACK]);
    }
    let thread = Box::leak(thread);
    thread.enter();
    let halted = thread.run();
    signals::set_mask(mask);
    assert_eq!(halted, Halted::Adopted, "a thread cannot begin");
    thread.ending = Some(Box::new(thread.cpu().clone()));
    thread
}

extern "C" fn end_current() {
    let Some(thread) = current() else {
        return;
    };
    if let Some(ending) = thread.ending.take() {
        let cpu = thread.cpu();
        *cpu = *ending;
        cpu.pc = cpu.x[30];
        cpu.x[0] = 0;
        thread.run();
        thread.finish();
    }
    let thread = CURRENT.replace(ptr::null_mut());
    drop(unsafe { Box::from_raw(thread) });
}

/// Runs a thread that instructions have created, until it ends itself.
pub(crate) fn run_child(child: Child) {
    let mut thread = Box::new(Thread::new(child.cpu));
    thread.number_place = child.number_place;
    thread.enter();
    thread.run();
    CURRENT.set(ptr::null_mut());
    thread.finish();
}

/// Calls a function for ARM64 on the calling thread. `prepare` sets what it
/// finds in registers and on the stack, and `finish` takes its results.
pub(crate) fn call<T>(
    function: u64,
    prepare: impl FnOnce(&mut Cpu),
    finish: impl FnOnce(&Cpu) -> T,
) -> T {
    current_or_new().call(function, prepare, finish)
}

impl Thread {
    pub(crate) fn new(cpu: Cpu) -> Self {
        let mut context = Context::new();
        context.cpu = cpu;
        Self {
            context,
            targets: Targets::default(),
            pending: Pending::default(),
            alternate_stack: AlternateStack::default(),
            number_place: 0,
            activity: AtomicU32::new(Activity::Inside as u32),
            creates_for: None,
            created: None,
            ending: None,
        }
    }

    /// Makes this the state of the calling thread.
    pub(crate) fn enter(&mut self) {
        CURRENT.set(self);
    }

    pub(crate) fn cpu(&mut self) -> &mut Cpu {
        &mut self.context.cpu
    }

    pub(crate) fn activity(&self) -> Activity {
        match self.activity.load(Ordering::Acquire) {
            1 => Activity::Outside,
            2 => Activity::Waiting,
            _ => Activity::Inside,
        }
    }

    /// Does something during which signals are answered at once. Those that
    /// came before are answered first.
    pub(crate) fn during<T>(&mut self, activity: Activity, work: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.activity.swap(activity as u32, Ordering::AcqRel);
        signals::answer_pending(self);
        let result = work(self);
        self.activity.store(before, Ordering::Release);
        result
    }

    pub(crate) fn call<T>(
        &mut self,
        function: u64,
        prepare: impl FnOnce(&mut Cpu),
        finish: impl FnOnce(&Cpu) -> T,
    ) -> T {
        let activity = self.activity.swap(Activity::Inside as u32, Ordering::AcqRel);
        let cpu = self.cpu();
        let kept = [cpu.pc, cpu.x[29], cpu.x[30], cpu.x[Cpu::STACK]];
        cpu.x[Cpu::STACK] &= !15;
        prepare(cpu);
        cpu.x[29] = 0;
        cpu.x[30] = program().back;
        cpu.pc = function;
        let halted = self.run();
        if halted != Halted::Back {
            self.leave_early();
        }
        let cpu = self.cpu();
        let result = finish(cpu);
        [cpu.pc, cpu.x[29], cpu.x[30], cpu.x[Cpu::STACK]] = kept;
        self.activity.store(activity as u32, Ordering::Release);
        result
    }

    /// Ends the thread although functions of the machine are not done.
    fn leave_early(&mut self) -> ! {
        self.ending = None;
        self.finish();
        calls::end_thread()
    }

    /// Runs instructions until they have done what they were asked for.
    pub(crate) fn run(&mut self) -> Halted {
        loop {
            match unsafe { translator().run(&mut self.context) } {
                Stop::Interrupted => signals::answer_pending(self),
                Stop::Elsewhere => {
                    let address = self.cpu().pc;
                    self.call_outside(address);
                }
                Stop::Instruction => {
                    if let Some(halted) = self.look_after_instruction() {
                        return halted;
                    }
                }
            }
        }
    }

    fn look_after_instruction(&mut self) -> Option<Halted> {
        let cpu = self.cpu();
        let address = cpu.pc;
        let op = decode(unsafe { (address as *const u32).read() });
        match op {
            Op::Supervisor => {
                cpu.pc += INSTRUCTION_LEN;
                return syscalls::answer(self);
            }
            Op::Halt(STAND_IN) => self.call_outside(address),
            Op::Halt(OWN) => return Some(self.halt(address)),
            Op::InvalidateInstructions { rt } => {
                let line = cpu.x.get(usize::from(rt)).copied().unwrap_or(0) & !(CACHE_LINE - 1);
                cpu.pc += INSTRUCTION_LEN;
                translator().invalidate(line..line + CACHE_LINE);
            }
            Op::Break(_) => signals::raise(self, libc::SIGTRAP),
            Op::Undefined | Op::Halt(_) => signals::raise(self, libc::SIGILL),
            op => {
                unsafe { cpu.execute(&op) };
                cpu.pc += INSTRUCTION_LEN;
            }
        }
        None
    }

    fn halt(&mut self, address: u64) -> Halted {
        let stub = unsafe { Stub::at(address) };
        match stub.name {
            BEGIN => Halted::Begun(stub.near),
            BACK => Halted::Back,
            ADOPTED => Halted::Adopted,
            name => unreachable!("our program has no function {name}"),
        }
    }

    /// Has the machine do what instructions have jumped to, and returns to them.
    fn call_outside(&mut self, address: u64) {
        let target = match self.targets.known(address) {
            Some(target) => target,
            None => {
                let target = self.during(Activity::Outside, |_| Target::find(address));
                self.targets.remember(address, target);
                target
            }
        };
        self.during(Activity::Outside, |thread| target.call(thread));
        let cpu = self.cpu();
        cpu.pc = cpu.x[30];
    }

    /// Lets the C library for ARM64 make everything for a thread that has
    /// another number than the calling one.
    pub(crate) fn create_child(&mut self, number: i32) -> Child {
        #[repr(C)]
        struct Attributes {
            flags: u32,
            stack: u64,
            stack_len: u64,
            guard_len: u64,
            policy: i32,
            priority: i32,
            reserved: [u8; 16],
        }
        let attributes = Attributes {
            flags: DETACHED,
            stack: 0,
            stack_len: STACK_LEN,
            guard_len: 4096,
            policy: 0,
            priority: 0,
            reserved: [0; 16],
        };
        let mut thread = 0_u64;
        self.creates_for = Some(number);
        let program = program();
        self.call(
            program.create_thread,
            |cpu| {
                cpu.x[0] = &raw mut thread as u64;
                cpu.x[1] = &raw const attributes as u64;
                cpu.x[2] = program.adopted;
                cpu.x[3] = 0;
            },
            |_| {},
        );
        self.creates_for = None;
        self.created.take().expect("the c library creates a thread")
    }

    /// Keeps a new thread instead of starting it, if one was asked for, and
    /// tells its number.
    pub(crate) fn keep_child(&mut self, child: &Child) -> Option<i32> {
        let number = self.creates_for?;
        self.created = Some(child.clone());
        Some(number)
    }

    /// Tells everybody that waits for the thread that it has ended.
    fn finish(&mut self) {
        let place = std::mem::take(&mut self.number_place);
        if place != 0 {
            unsafe {
                AtomicU32::from_ptr(place as *mut u32).store(0, Ordering::Release);
                let wake = libc::FUTEX_WAKE as u64;
                memory::call(libc::SYS_futex, [place, wake, 1, 0, 0, 0]);
            }
        }
    }
}

/// A function that halts, as its library describes it.
pub(crate) struct Stub {
    /// What its number leads to, or itself if that is zero.
    pub(crate) near: u64,
    pub(crate) name: &'static str,
    pub(crate) library: &'static str,
}

impl Stub {
    pub(crate) unsafe fn at(address: u64) -> Self {
        let word = |index: u64| unsafe { ((address + index * 4) as *const i32).read() };
        let near = |index| address.wrapping_add_signed(word(index).into());
        let text = |index| {
            let text = unsafe { CStr::from_ptr(near(index) as *const _) };
            text.to_str().expect("names of functions are text")
        };
        Self {
            near: near(1),
            name: text(2),
            library: text(3),
        }
    }
}

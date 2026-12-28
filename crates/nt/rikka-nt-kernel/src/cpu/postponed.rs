use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::{Condvar, Mutex};

use super::User;
use super::compat;
use super::driver::{DriverFunction, driver_stub, number_functions, write_code};
use super::entry::{Frame, RawEntry, SERVICE_COUNT, register, services};
use crate::memory::{Placement, Protect};
use crate::process::Process;

/// What a stub keeps of an argument.
#[derive(Clone, Copy, Debug)]
pub enum Captured {
    Word,
    /// An address of the driver's own that a handle points to.
    Object,
    /// Those of an array of handles as long as the argument `count` says.
    Objects {
        count: usize,
    },
    /// The words of an array with so many for each the argument `count` counts.
    Words {
        count: usize,
        each: u8,
    },
    /// So many words.
    Few(u8),
    /// Rows with so many words each, as many as the second word says of what
    /// the argument `request` points to.
    Rows {
        request: usize,
        each: u8,
    },
    /// Nothing: calls that do give something do not wait.
    Null,
    /// As many bytes as stand behind the address the handle `object` points
    /// to; calls for objects with none there do not wait.
    Contents {
        object: usize,
    },
}

/// Set in the address of an array of handles that has the addresses behind the
/// handles in their place.
pub const IS_ARRAY_OF_OBJECTS: u64 = 1 << 63;

/// The longest contents that wait.
pub const LONGEST_CONTENTS: u32 = 4096;

const MOST_COUNTED: u8 = 16;
const MOST_ROWS: u32 = LONGEST_CONTENTS / 16;
const HEADER_LEN: u8 = 8;
const CONTROL_AT: u8 = 8;
const REFUSAL_AT: u64 = 16;
const AREA_LEN: usize = 0x1_0000;
const AREAS: usize = 16;
const MARGIN: usize = 0x2000;

#[derive(Debug, Default)]
struct Outstanding {
    count: Mutex<u32>,
    changed: Condvar,
}

#[derive(Debug)]
struct Area {
    start: u64,
    outstanding: Arc<Outstanding>,
}

#[derive(Clone, Copy, Debug)]
struct Position {
    area: usize,
    from: u64,
}

/// Where the waiting calls for an object of a driver lie.
#[derive(Debug)]
pub struct Postponed {
    control: u64,
    areas: Vec<Area>,
    position: Mutex<Position>,
}

/// Calls that waited, for a thread to make them in the order they were taken.
#[derive(Debug)]
pub struct Calls {
    from: u64,
    to: u64,
    outstanding: Arc<Outstanding>,
}

impl Calls {
    /// Makes the calls.
    pub fn make(self) {
        let mut at = self.from;
        while at < self.to {
            let [number, len] = unsafe { (at as *const [u32; 2]).read() };
            let mut frame = Frame::written(number, at + u64::from(HEADER_LEN));
            if let Some(behind) = BEHIND[number as usize].get() {
                unsafe { (behind.entry)(&mut frame) };
            }
            at += u64::from(len.max(u32::from(HEADER_LEN)));
        }
    }
}

impl Drop for Calls {
    fn drop(&mut self) {
        *self.outstanding.count.lock() -= 1;
        self.outstanding.changed.notify_all();
    }
}

/// What is found behind the address in the memory of an object that calls wait
/// for.
pub const CONTROL_LEN: u64 = 16;

impl Postponed {
    /// Lets calls wait; `control` lies right behind the address of the object
    /// in the memory its handle means.
    pub fn new(control: u64) -> Result<Self, NtStatus> {
        let memory = &Process::current().memory;
        let all = memory.allocate(AREA_LEN * AREAS, Placement::ANYWHERE, Protect::READ_WRITE)?;
        let areas = (0..AREAS).map(|index| Area {
            start: (all.start + index * AREA_LEN) as u64,
            outstanding: Arc::default(),
        });
        let made = Self {
            control,
            areas: areas.collect(),
            position: Mutex::new(Position {
                area: 0,
                from: all.start as u64,
            }),
        };
        made.open(all.start as u64)?;
        Ok(made)
    }

    fn open(&self, start: u64) -> Result<(), NtStatus> {
        let limit = start + (AREA_LEN - MARGIN) as u64;
        User::new(self.control).write([start as u32, limit as u32])
    }

    fn end(&self) -> Option<u64> {
        User::<u32>::new(self.control).read().ok().map(u64::from)
    }

    /// Whether calls of [`Order::WaitsIfAllowed`] wait from now on.
    pub fn allow(&self, are_allowed: bool) {
        let at = self.control + REFUSAL_AT - u64::from(CONTROL_AT);
        if let Err(status) = User::new(at).write(u32::from(!are_allowed)) {
            tracing::warn!(%status, "failed to keep calls from waiting");
        }
    }

    /// Whether there are calls that nobody took yet.
    pub fn is_waiting(&self) -> bool {
        self.end()
            .is_some_and(|end| end != self.position.lock().from)
    }

    /// Takes the calls that wait; only for the thread that makes them.
    pub fn take(&self) -> Option<Calls> {
        let mut position = self.position.lock();
        let (from, to) = (position.from, self.end()?);
        if from == to {
            return None;
        }
        position.from = to;
        let outstanding = self.areas[position.area].outstanding.clone();
        *outstanding.count.lock() += 1;
        Some(Calls {
            from,
            to,
            outstanding,
        })
    }

    /// Whether the area calls are written into is full. After everything in it
    /// was taken, [`Self::move_on`] makes room for more.
    pub fn is_full(&self) -> bool {
        let start = self.areas[self.position.lock().area].start;
        self.end()
            .is_some_and(|end| end > start + (AREA_LEN - MARGIN) as u64)
    }

    /// Goes on in the next area, once the calls taken from there are made.
    pub fn move_on(&self) {
        let mut position = self.position.lock();
        let next = (position.area + 1) % AREAS;
        let Area { start, outstanding } = &self.areas[next];
        let mut count = outstanding.count.lock();
        while *count != 0 {
            count = outstanding.changed.wait(count);
        }
        *position = Position {
            area: next,
            from: *start,
        };
        if let Err(status) = self.open(*start) {
            tracing::warn!(%status, "failed to let calls wait");
        }
    }
}

impl Drop for Postponed {
    fn drop(&mut self) {
        let memory = &Process::current().memory;
        if let Err(status) = memory.release(self.areas[0].start as usize, 0) {
            tracing::warn!(%status, "failed to free waiting calls");
        }
    }
}

#[derive(Clone, Copy)]
struct Behind {
    entry: RawEntry,
    settle: fn(u64),
}

static BEHIND: [OnceLock<Behind>; SERVICE_COUNT] = [const { OnceLock::new() }; SERVICE_COUNT];

unsafe extern "sysv64" fn settled(frame: &mut Frame) -> u64 {
    let Some(behind) = BEHIND[frame.number as usize].get() else {
        return 0;
    };
    if let Ok(object) = frame.argument(0) {
        (behind.settle)(object);
    }
    unsafe { (behind.entry)(frame) }
}

/// How the calls of a function relate to those that wait.
#[derive(Clone, Copy, Debug)]
pub enum Order {
    /// They wait too, with this kept of the arguments after the first.
    Waits(&'static [Captured]),
    /// The same as long as [`Postponed::allow`] says so.
    WaitsIfAllowed(&'static [Captured]),
    /// Those that wait are taken first.
    Settles,
    /// They have nothing to do with each other.
    Free,
}

/// Makes functions for code of 32 bits, whose first argument is the object
/// calls wait for; `settle` is given it to have all of them taken.
pub fn postponing_functions(
    functions: &[DriverFunction],
    order: impl Fn(&str) -> Order,
    settle: fn(u64),
) -> Result<Vec<u64>, NtStatus> {
    const ALIGNMENT: usize = 16;
    const PADDING: u8 = 0xcc;
    let first = number_functions(functions)?;
    let mut code = Vec::new();
    let mut starts = Vec::with_capacity(functions.len());
    for (number, function) in (first..).zip(functions) {
        starts.push(code.len() as u64);
        let order = order(function.name);
        if !matches!(order, Order::Free) {
            let entry = services::TABLE[number as usize].load(Ordering::Relaxed);
            let entry = unsafe { std::mem::transmute::<*mut (), RawEntry>(entry) };
            BEHIND[number as usize].get_or_init(|| Behind { entry, settle });
            register(number, settled);
        }
        code.extend(match order {
            Order::Waits(captured) => stub(number, captured, false),
            Order::WaitsIfAllowed(captured) => stub(number, captured, true),
            Order::Settles | Order::Free => driver_stub(number, function.floats, true),
        });
        code.resize(code.len().next_multiple_of(ALIGNMENT), PADDING);
    }
    let base = write_code(&code)?;
    Ok(starts.into_iter().map(|start| base + start).collect())
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum Register {
    Eax,
    Ecx,
    Edx,
    Ebx,
    Esp,
    Esi = 6,
    Edi,
}

use Register::{Eax, Ebx, Ecx, Edi, Edx, Esi, Esp};

#[derive(Clone, Copy)]
#[repr(u8)]
enum Condition {
    Zero = 4,
    NotZero = 5,
    Above = 7,
}

#[derive(Default)]
struct Code {
    bytes: Vec<u8>,
    refusals: Vec<usize>,
}

#[must_use]
struct Ahead(usize);

impl Code {
    fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }

    fn place(&mut self, register: u8, base: Register, offset: u8) {
        const WITH_BYTE: u8 = 0x40;
        const FROM_STACK: u8 = 0x24;
        assert!(offset < 0x80);
        self.bytes.push(WITH_BYTE | register << 3 | base as u8);
        if matches!(base, Esp) {
            self.bytes.push(FROM_STACK);
        }
        self.bytes.push(offset);
    }

    fn load(&mut self, to: Register, base: Register, offset: u8) {
        self.put(&[0x8b]);
        self.place(to as u8, base, offset);
    }

    fn store(&mut self, base: Register, offset: u8, from: Register) {
        self.put(&[0x89]);
        self.place(from as u8, base, offset);
    }

    fn store_number(&mut self, base: Register, offset: u8, number: u32) {
        self.put(&[0xc7]);
        self.place(0, base, offset);
        self.put(&number.to_le_bytes());
    }

    fn address(&mut self, to: Register, base: Register, offset: u8) {
        self.put(&[0x8d]);
        self.place(to as u8, base, offset);
    }

    fn load_long(&mut self, from: Register) {
        self.put(&[0xf3, 0x0f, 0x7e, from as u8]);
    }

    fn store_long(&mut self, to: Register) {
        self.put(&[0x66, 0x0f, 0xd6, to as u8]);
    }

    fn add(&mut self, to: Register, amount: i8) {
        self.put(&[0x83, 0xc0 | to as u8, amount as u8]);
    }

    fn copy(&mut self, to: Register, from: Register) {
        self.put(&[0x89, 0xc0 | (from as u8) << 3 | to as u8]);
    }

    fn test(&mut self, register: Register) {
        self.put(&[0x85, 0xc0 | (register as u8) << 3 | register as u8]);
    }

    fn compare(&mut self, register: Register, number: u32) {
        self.put(&[0x81, 0xf8 | register as u8]);
        self.put(&number.to_le_bytes());
    }

    fn jump_ahead(&mut self, when: Condition) -> Ahead {
        self.put(&[0x70 | when as u8, 0]);
        Ahead(self.bytes.len())
    }

    fn land(&mut self, Ahead(from): Ahead) {
        let distance = self.bytes.len() - from;
        assert!(distance < 0x80);
        self.bytes[from - 1] = distance as u8;
    }

    fn jump_back(&mut self, when: Condition, to: usize) {
        self.put(&[0x70 | when as u8, 0]);
        let distance = self.bytes.len() - to;
        assert!(distance <= 0x80);
        let last = self.bytes.len() - 1;
        self.bytes[last] = (distance as u8).wrapping_neg();
    }

    fn refuse(&mut self, when: Condition) {
        self.put(&[0x0f, 0x80 | when as u8, 0, 0, 0, 0]);
        self.refusals.push(self.bytes.len());
    }

    fn save_registers(&mut self) {
        self.put(&[0x56, 0x57, 0x53]);
    }

    fn restore_registers(&mut self) {
        self.put(&[0x5b, 0x5f, 0x5e]);
    }
}

const fn slot_of(index: usize) -> u8 {
    HEADER_LEN + 8 * index as u8
}

fn stub(number: u32, captured: &[Captured], may_be_refused: bool) -> Vec<u8> {
    const LIMIT_AT: u8 = 12;
    const WORD: u8 = 4;
    const LONG: i8 = 8;
    const ARGUMENTS_AT: u8 = 16;
    let count = captured.len() + 1;
    let given = |index: usize| ARGUMENTS_AT + WORD * index as u8;
    let mut code = Code::default();
    code.save_registers();
    code.load(Esi, Esp, given(0));
    code.load(Edi, Esi, CONTROL_AT);
    code.put(&[0x3b]);
    code.place(Edi as u8, Esi, LIMIT_AT);
    code.refuse(Condition::Above);
    if may_be_refused {
        code.load(Eax, Esi, REFUSAL_AT as u8);
        code.test(Eax);
        code.refuse(Condition::NotZero);
    }
    let mut counted = Vec::new();
    for (index, argument) in (1..).zip(captured) {
        match *argument {
            Captured::Objects { count } | Captured::Words { count, .. } => counted.push(count),
            Captured::Null => {
                code.load(Eax, Esp, given(index));
                code.test(Eax);
                code.refuse(Condition::NotZero);
            }
            Captured::Contents { object } => {
                code.load(Eax, Esp, given(object));
                code.load(Eax, Eax, CONTROL_AT);
                code.test(Eax);
                code.refuse(Condition::Zero);
            }
            Captured::Rows { request, .. } => {
                code.load(Eax, Esp, given(request));
                code.load(Ecx, Eax, WORD);
                code.compare(Ecx, MOST_ROWS);
                code.refuse(Condition::Above);
            }
            Captured::Word | Captured::Object | Captured::Few(_) => {}
        }
    }
    counted.sort_unstable();
    counted.dedup();
    for index in counted {
        code.load(Ecx, Esp, given(index));
        code.compare(Ecx, MOST_COUNTED.into());
        code.refuse(Condition::Above);
    }
    code.store_number(Edi, 0, number);
    code.store(Edi, slot_of(0), Esi);
    code.store_number(Edi, slot_of(0) + WORD, 0);
    code.address(Ebx, Edi, slot_of(count));
    for (index, argument) in (1..).zip(captured) {
        let slot = slot_of(index);
        code.load(Eax, Esp, given(index));
        let is_marked = matches!(argument, Captured::Objects { .. });
        let mark = if is_marked {
            (IS_ARRAY_OF_OBJECTS >> 32) as u32
        } else {
            0
        };
        code.store_number(Edi, slot + WORD, mark);
        if matches!(argument, Captured::Word | Captured::Null) {
            code.store(Edi, slot, Eax);
            continue;
        }
        code.store_number(Edi, slot, 0);
        code.test(Eax);
        let nothing = code.jump_ahead(Condition::Zero);
        code.store(Edi, slot, Ebx);
        match *argument {
            Captured::Word | Captured::Null => {}
            Captured::Object => {
                code.load_long(Eax);
                code.store_long(Ebx);
                code.add(Ebx, LONG);
            }
            Captured::Objects { count } => {
                code.load(Ecx, Esp, given(count));
                code.test(Ecx);
                let none = code.jump_ahead(Condition::Zero);
                let again = code.bytes.len();
                code.load(Edx, Eax, 0);
                code.put(&[0x66, 0x0f, 0xef, 0xc0]);
                code.test(Edx);
                let empty = code.jump_ahead(Condition::Zero);
                code.load_long(Edx);
                code.land(empty);
                code.store_long(Ebx);
                code.add(Ebx, LONG);
                code.add(Eax, WORD as i8);
                code.add(Ecx, -1);
                code.jump_back(Condition::NotZero, again);
                code.land(none);
            }
            Captured::Words { count, each } => {
                code.load(Ecx, Esp, given(count));
                if each != 1 {
                    code.put(&[0x6b, 0xc9, each]);
                }
                copy_words(&mut code);
            }
            Captured::Few(words) => {
                code.put(&[0xb9]);
                code.put(&u32::from(words).to_le_bytes());
                copy_words(&mut code);
            }
            Captured::Rows { request, each } => {
                code.load(Ecx, Esp, given(request));
                code.load(Ecx, Ecx, WORD);
                if u32::from(each) * 4 == VECTOR {
                    copy_vectors(&mut code, 1);
                } else {
                    code.put(&[0x6b, 0xc9, each]);
                    copy_words(&mut code);
                }
            }
            Captured::Contents { object } => {
                code.load(Ecx, Esp, given(object));
                code.load(Ecx, Ecx, CONTROL_AT);
                copy_vectors(&mut code, VECTOR as i8);
            }
        }
        code.land(nothing);
    }
    code.add(Ebx, 7);
    code.put(&[0x83, 0xe3, 0xf8]);
    code.copy(Eax, Ebx);
    code.put(&[0x29, 0xf8]);
    code.store(Edi, WORD, Eax);
    code.store(Esi, CONTROL_AT, Ebx);
    code.restore_registers();
    code.put(&[0x31, 0xc0]);
    code.put(&[0xc2]);
    code.put(&(count as u16 * u16::from(WORD)).to_le_bytes());
    let refused = code.bytes.len();
    code.restore_registers();
    code.put(&compat::stub(number));
    for from in std::mem::take(&mut code.refusals) {
        let distance = (refused - from) as u32;
        code.bytes[from - 4..from].copy_from_slice(&distance.to_le_bytes());
    }
    code.bytes
}

const VECTOR: u32 = 16;

fn copy_vectors(code: &mut Code, step: i8) {
    code.test(Ecx);
    let none = code.jump_ahead(Condition::Zero);
    let again = code.bytes.len();
    code.put(&[0x0f, 0x10, 0x00]);
    code.put(&[0x0f, 0x11, 0x03]);
    code.add(Eax, VECTOR as i8);
    code.add(Ebx, VECTOR as i8);
    code.add(Ecx, -step);
    code.jump_back(Condition::NotZero, again);
    code.land(none);
}

fn copy_words(code: &mut Code) {
    const WORD: i8 = 4;
    code.test(Ecx);
    let none = code.jump_ahead(Condition::Zero);
    let again = code.bytes.len();
    code.load(Edx, Eax, 0);
    code.store(Ebx, 0, Edx);
    code.add(Eax, WORD);
    code.add(Ebx, WORD);
    code.add(Ecx, -1);
    code.jump_back(Condition::NotZero, again);
    code.land(none);
}

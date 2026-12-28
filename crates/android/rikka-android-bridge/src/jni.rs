use std::ffi::{CStr, c_char};
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_android_cpu::{Closure, Frame, call_guest, call_with_frame};
use rikka_arm64::Cpu;

use crate::calls::{answer_unknown, find_symbol, push};
use crate::thread::call;

const RUNTIME: &str = "libnativehelper.so";
const VERSION: u64 = 0x0001_0006;
const GET_ENVIRONMENT: usize = 6;
const NEW_OBJECT: usize = 28;
const VIRTUAL_CALLS: usize = 34;
const DIRECT_CALLS: usize = 64;
const STATIC_CALLS: usize = 114;
const RESULTS: usize = 10;
const FORMS: usize = 3;
const TABLE_LEN: usize = STATIC_CALLS + RESULTS * FORMS;

const REGISTERS: usize = 8;
const REGISTERS_OUTSIDE: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Nothing,
    Boolean,
    Byte,
    Character,
    Short,
    Int,
    Single,
    Double,
    Long,
}

impl Kind {
    const fn of(letter: u8) -> Self {
        match letter {
            b'V' => Self::Nothing,
            b'Z' => Self::Boolean,
            b'B' => Self::Byte,
            b'C' => Self::Character,
            b'S' => Self::Short,
            b'I' => Self::Int,
            b'F' => Self::Single,
            b'D' => Self::Double,
            _ => Self::Long,
        }
    }

    const fn has_point(self) -> bool {
        matches!(self, Self::Single | Self::Double)
    }

    const fn whole(self, value: u64) -> u64 {
        match self {
            Self::Nothing | Self::Long | Self::Double => value,
            Self::Boolean => value as u8 as u64,
            Self::Byte => value as i8 as i32 as u32 as u64,
            Self::Character => value as u16 as u64,
            Self::Short => value as i16 as i32 as u32 as u64,
            Self::Int | Self::Single => value as u32 as u64,
        }
    }
}

fn kinds(shorty: &CStr) -> Vec<Kind> {
    shorty.to_bytes().iter().copied().map(Kind::of).collect()
}

static TABLE: OnceLock<[u64; TABLE_LEN]> = OnceLock::new();
static GET_SHORTY: AtomicU64 = AtomicU64::new(0);

struct Environment(*const *const u64);

impl Environment {
    fn current() -> Option<Self> {
        let get_runtimes = find_symbol(RUNTIME, "JNI_GetCreatedJavaVMs")?;
        let mut runtime: *const *const u64 = ptr::null();
        let mut count = 0_i32;
        let mut environment: *const *const u64 = ptr::null();
        unsafe {
            let place = &raw mut runtime as u64;
            call_guest(get_runtimes, [place, 1, &raw mut count as u64, 0, 0, 0]);
            if count < 1 || runtime.is_null() {
                return None;
            }
            let get_environment = (*runtime).add(GET_ENVIRONMENT).read();
            let place = &raw mut environment as u64;
            call_guest(get_environment, [runtime as u64, place, VERSION, 0, 0, 0]);
        }
        (!environment.is_null()).then_some(Self(environment))
    }

    fn call<const LEN: usize>(&self, function: usize, arguments: [u64; LEN]) -> u64 {
        let mut all = [self.0 as u64, 0, 0, 0, 0, 0];
        all[1..=LEN].copy_from_slice(&arguments);
        unsafe { call_guest((*self.0).add(function).read(), all) }
    }
}

pub(crate) fn tell_processor(name: &CStr) -> Option<()> {
    const FIND_CLASS: usize = 6;
    const CLEAR_EXCEPTION: usize = 17;
    const FIND_STATIC_FIELD: usize = 144;
    const SET_STATIC_OBJECT: usize = 154;
    const NEW_TEXT: usize = 167;
    const NEW_ARRAY: usize = 172;
    const PUSH_FRAME: usize = 19;
    const POP_FRAME: usize = 20;
    const ROOM: u64 = 16;
    let text = |text: &CStr| text.as_ptr() as u64;
    let environment = Environment::current()?;
    environment.call(PUSH_FRAME, [ROOM]);
    let build = environment.call(FIND_CLASS, [text(c"android/os/Build")]);
    let texts = environment.call(FIND_CLASS, [text(c"java/lang/String")]);
    let name = environment.call(NEW_TEXT, [text(name)]);
    let names = environment.call(NEW_ARRAY, [1, texts, name]);
    for (field, kind, value) in [
        (c"CPU_ABI", c"Ljava/lang/String;", name),
        (c"SUPPORTED_ABIS", c"[Ljava/lang/String;", names),
        (c"SUPPORTED_64_BIT_ABIS", c"[Ljava/lang/String;", names),
    ] {
        match environment.call(FIND_STATIC_FIELD, [build, text(field), text(kind)]) {
            0 => _ = environment.call(CLEAR_EXCEPTION, []),
            field => _ = environment.call(SET_STATIC_OBJECT, [build, field, value]),
        }
    }
    environment.call(POP_FRAME, [0]);
    Some(())
}

pub(crate) fn learn(get_shorty: u64) -> Option<()> {
    GET_SHORTY.store(get_shorty, Ordering::Release);
    let environment = Environment::current()?;
    let table = unsafe { (*environment.0).cast::<[u64; TABLE_LEN]>().read() };
    TABLE.set(table).ok();
    Some(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct JniCall {
    with_array: u64,
    before_method: usize,
    has_list: bool,
}

impl JniCall {
    pub(crate) fn at(address: u64) -> Option<Self> {
        let table = TABLE.get()?;
        let index = table.iter().position(|function| *function == address)?;
        let groups = [
            (NEW_OBJECT, 1, 2),
            (VIRTUAL_CALLS, RESULTS, 2),
            (DIRECT_CALLS, RESULTS, 3),
            (STATIC_CALLS, RESULTS, 2),
        ];
        groups
            .into_iter()
            .find_map(|(first, results, before_method)| {
                let at = index
                    .checked_sub(first)
                    .filter(|at| *at < results * FORMS)?;
                let form = at % FORMS;
                (form < FORMS - 1).then(|| Self {
                    with_array: table[index - form + FORMS - 1],
                    before_method,
                    has_list: form == 1,
                })
            })
    }

    pub(crate) fn call(self, cpu: &mut Cpu) {
        let environment = cpu.x[0];
        let method = cpu.x[self.before_method];
        let get_shorty = GET_SHORTY.load(Ordering::Acquire);
        let shorty = unsafe { call_guest(get_shorty, [environment, method, 0, 0, 0, 0]) };
        let kinds = kinds(unsafe { CStr::from_ptr(shorty as *const c_char) });
        let list = self.before_method + 1;
        let mut arguments = match self.has_list {
            true => unsafe { Arguments::of_list(cpu.x[list]) },
            false => Arguments::behind(cpu, list),
        };
        let values: Vec<u64> = kinds[1..]
            .iter()
            .map(|kind| unsafe { arguments.next(*kind) })
            .collect();
        let mut frame = Frame::default();
        frame.whole[..list].copy_from_slice(&cpu.x[..list]);
        frame.whole[list] = values.as_ptr() as u64;
        unsafe { call_with_frame(self.with_array, &mut frame, 0) };
        cpu.x[0] = kinds[0].whole(frame.whole[0]);
        cpu.v[0] = frame.vectors[0];
    }
}

struct Arguments {
    whole: [u64; REGISTERS],
    vectors: [u64; REGISTERS],
    next_whole: usize,
    next_vector: usize,
    stack: u64,
}

impl Arguments {
    fn behind(cpu: &Cpu, first: usize) -> Self {
        Self {
            whole: std::array::from_fn(|index| cpu.x[index]),
            vectors: std::array::from_fn(|index| cpu.v[index] as u64),
            next_whole: first,
            next_vector: 0,
            stack: cpu.x[Cpu::STACK],
        }
    }

    unsafe fn of_list(list: u64) -> Self {
        #[repr(C)]
        struct List {
            stack: u64,
            whole_end: u64,
            vector_end: u64,
            whole_offset: i32,
            vector_offset: i32,
        }
        const WHOLE_LEN: usize = 8;
        const VECTOR_LEN: usize = 16;
        let list = unsafe { (list as *const List).read() };
        let left = |offset: i32, len: usize| (-offset.min(0)) as usize / len;
        let read = |end: u64, len: usize, index: usize, next: usize| match index < next {
            true => 0,
            false => {
                let at = end - ((REGISTERS - index) * len) as u64;
                unsafe { (at as *const u64).read() }
            }
        };
        let next_whole = REGISTERS - left(list.whole_offset, WHOLE_LEN);
        let next_vector = REGISTERS - left(list.vector_offset, VECTOR_LEN);
        Self {
            whole: std::array::from_fn(|index| read(list.whole_end, WHOLE_LEN, index, next_whole)),
            vectors: std::array::from_fn(|index| {
                read(list.vector_end, VECTOR_LEN, index, next_vector)
            }),
            next_whole,
            next_vector,
            stack: list.stack,
        }
    }

    unsafe fn next(&mut self, kind: Kind) -> u64 {
        let (registers, next) = match kind.has_point() {
            true => (&self.vectors, &mut self.next_vector),
            false => (&self.whole, &mut self.next_whole),
        };
        let value = match registers.get(*next) {
            Some(value) => {
                *next += 1;
                *value
            }
            None => {
                let value = unsafe { (self.stack as *const u64).read() };
                self.stack += 8;
                value
            }
        };
        match kind {
            Kind::Single => (f64::from_bits(value) as f32).to_bits().into(),
            kind => kind.whole(value),
        }
    }
}

pub(crate) fn answer(function: u64, shorty: Option<&CStr>, is_critical: bool) -> Closure {
    let Some(shorty) = shorty else {
        return Box::new(move |frame| {
            frame.extra = function;
            answer_unknown(frame);
        });
    };
    let mut kinds = kinds(shorty);
    let result = kinds.remove(0);
    if !is_critical {
        kinds.splice(..0, [Kind::Long; 2]);
    }
    Box::new(move |frame| {
        let arguments = arrange(frame, &kinds);
        let prepare = |cpu: &mut Cpu| {
            cpu.x[..REGISTERS].copy_from_slice(&arguments.whole);
            for (to, value) in cpu.v.iter_mut().zip(arguments.vectors) {
                *to = value.into();
            }
            push(cpu, &arguments.stack);
        };
        let (whole, vector) = call(function, prepare, |cpu| (cpu.x[0], cpu.v[0]));
        frame.whole[0] = result.whole(whole);
        frame.vectors[0] = vector;
    })
}

#[derive(Default)]
struct Arranged {
    whole: [u64; REGISTERS],
    vectors: [u64; REGISTERS],
    stack: Vec<u64>,
}

fn arrange(frame: &Frame, kinds: &[Kind]) -> Arranged {
    let mut arranged = Arranged::default();
    let (mut whole_from, mut vectors_from, mut stack_from) = (0, 0, frame.stack);
    let (mut whole_to, mut vectors_to) = (0, 0);
    let mut from_stack = || {
        let value = unsafe { (stack_from as *const u64).read() };
        stack_from += 8;
        value
    };
    for kind in kinds {
        let (value, registers, next) = if kind.has_point() {
            let value = match frame.vectors.get(vectors_from) {
                Some(value) => *value as u64,
                None => from_stack(),
            };
            vectors_from += 1;
            (value, &mut arranged.vectors, &mut vectors_to)
        } else {
            let value = match frame.whole[..REGISTERS_OUTSIDE].get(whole_from) {
                Some(value) => *value,
                None => from_stack(),
            };
            whole_from += 1;
            (value, &mut arranged.whole, &mut whole_to)
        };
        let value = kind.whole(value);
        match registers.get_mut(*next) {
            Some(place) => {
                *place = value;
                *next += 1;
            }
            None => arranged.stack.push(value),
        }
    }
    arranged
}

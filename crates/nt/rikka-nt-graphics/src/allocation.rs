use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes};
use rikka_nt_kernel::subsystem::{DONE, ObjectRef, Reply, User, copy_out};
use rikka_sync::Mutex;

use crate::kmt::structures;
use crate::primary;
use crate::shared::{Held, Shareable, Shared, SharedMemory, Turns};

structures! {
    Create {
        device: u32,
        resource: u32,
        number: u32,
        padding: u32,
        runtime_data: u64,
        runtime_data_len: u32,
        more_padding: u32,
        driver_data: u64,
        driver_data_len: u32,
        count: u32,
        allocations: u64,
        flags: u32,
        end: u32,
        runtime_handle: u64,
    }
    Standard {
        kind: u32,
        padding: u32,
        len: u64,
    }
    AllocationPart {
        number: u32,
        padding: u32,
        memory: u64,
    }
    ProgramMemory {
        mark: u32,
        is_section: u32,
        memory: u64,
        len: u64,
    }
    Destroy {
        device: u32,
        resource: u32,
        allocations: u64,
        count: u32,
        end: u32,
    }
    Describe {
        device: u32,
        padding: u32,
        handle: Handle,
        runtime_data: u64,
        runtime_data_len: u32,
        all_driver_data_len: u32,
        driver_data_len: u32,
        count: u32,
    }
    Open {
        device: u32,
        padding: u32,
        handle: Handle,
        count: u32,
        more_padding: u32,
        allocations: u64,
        runtime_data_len: u32,
        yet_more_padding: u32,
        runtime_data: u64,
        driver_data_len: u32,
        still_more_padding: u32,
        driver_data: u64,
        all_driver_data_len: u32,
        last_padding: u32,
        all_driver_data: u64,
        resource: u32,
        turns: u32,
        turns_data: u64,
        turns_data_len: u32,
        fence: u32,
    }
    OpenByName {
        access: u32,
        padding: u32,
        attributes: User<ObjectAttributes>,
        handle: Handle,
    }
    CreateTurns {
        key: u64,
        number: u32,
        turns: u32,
    }
    OpenTurns {
        number: u32,
        turns: u32,
    }
    Take {
        turns: u32,
        padding: u32,
        key: u64,
        patience: User<i64>,
        fence: u64,
    }
    Leave {
        turns: u32,
        padding: u32,
        key: u64,
        fence: u64,
    }
    Data {
        address: u64,
        len: u32,
        end: u32,
    }
}

const _: () = assert!(size_of::<Create>() == 72);
const _: () = assert!(size_of::<Open>() == 104);
const _: () = assert!(size_of::<Describe>() == 40);

#[derive(Debug, Default)]
pub(crate) struct Texture {
    pub(crate) runtime: Vec<u8>,
    pub(crate) driver: Vec<u8>,
}

#[derive(Debug)]
enum Known {
    Private,
    Texture(Held<SharedMemory>),
    Turns(Held<Turns>),
}

const OF_SECTION: u32 = 1 << 17;

impl ProgramMemory {
    const MARK: u32 = u32::from_le_bytes(*b"PRGM");

    fn to_bytes(self) -> Vec<u8> {
        let front = [self.mark, self.is_section].map(u32::to_le_bytes);
        let rest = [self.memory, self.len].map(u64::to_le_bytes);
        [front.as_flattened(), rest.as_flattened()].concat()
    }

    pub(crate) fn read(at: u64, len: u32) -> Option<Self> {
        let is_whole = len as usize == size_of::<Self>();
        let read = is_whole.then(|| User::<Self>::new(at).read().ok())??;
        (read.mark == Self::MARK).then_some(read)
    }
}

static KNOWN: Mutex<Option<HashMap<u32, Known>>> = Mutex::new(None);

fn know(known: Known) -> u32 {
    const STEP: u32 = 0x40;
    static NEXT: AtomicU32 = AtomicU32::new(0x5001_0000);
    let number = NEXT.fetch_add(STEP, Ordering::Relaxed);
    KNOWN.lock().get_or_insert_default().insert(number, known);
    number
}

pub(crate) fn memory(number: u32) -> Option<Shared<SharedMemory>> {
    match KNOWN.lock().as_ref()?.get(&number)? {
        Known::Texture(memory) => memory.get(),
        Known::Turns(_) | Known::Private => None,
    }
}

fn program_memory_of(asked: &Create) -> Result<ProgramMemory, NtStatus> {
    const EXISTING_HEAP: u32 = 1;
    let standard = User::<Standard>::new(asked.driver_data).read()?;
    let part = User::<AllocationPart>::new(asked.allocations).read()?;
    if standard.kind != EXISTING_HEAP || part.memory == 0 {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    Ok(ProgramMemory {
        mark: ProgramMemory::MARK,
        is_section: (asked.flags & OF_SECTION != 0).into(),
        memory: part.memory,
        len: standard.len,
    })
}

fn turns(number: u32) -> Result<Shared<Turns>, NtStatus> {
    match KNOWN.lock().as_ref().and_then(|known| known.get(&number)) {
        Some(Known::Turns(turns)) => turns.get(),
        _ => None,
    }
    .ok_or(NtStatus::INVALID_PARAMETER)
}

fn read_all(at: u64, len: u32) -> Result<Vec<u8>, NtStatus> {
    User::<u8>::new(at).read_all(len as usize)
}

fn noted_turns(runtime: &[u8]) -> Option<Shared<Turns>> {
    let (words, _) = runtime.as_chunks();
    let mut numbers = words.iter().map(|word| u32::from_le_bytes(*word));
    numbers.find_map(Shared::from_number)
}

pub(crate) fn create(request: User<Create>) -> Reply {
    const IS_SHARED: u32 = 1 << 1;
    const WITH_HANDLES: u32 = 1 << 6;
    const IS_STANDARD: u32 = 1 << 16;
    let mut asked = request.read()?;
    asked.number = 0;
    if asked.flags & IS_SHARED == 0 {
        asked.resource = know(Known::Private);
    } else {
        let driver = if asked.flags & IS_STANDARD == 0 {
            read_all(asked.driver_data, asked.driver_data_len)?
        } else {
            program_memory_of(&asked)?.to_bytes()
        };
        let runtime = read_all(asked.runtime_data, asked.runtime_data_len)?;
        tracing::debug!(asked.flags, ?runtime, ?driver, "shared allocation");
        let turns = noted_turns(&runtime);
        let made = Shared::new(|| {
            let memory = SharedMemory::described(Texture {
                runtime: runtime.to_vec(),
                driver: driver.to_vec(),
            });
            if let Some(turns) = turns {
                memory.share_turns(turns);
            }
            memory
        });
        if asked.flags & WITH_HANDLES == 0 {
            asked.number = made.number();
        }
        asked.resource = know(Known::Texture(made.hold()));
    }
    User::<u32>::new(asked.allocations).write(asked.resource)?;
    request.write(asked)?;
    DONE
}

pub(crate) fn destroy(request: User<Destroy>) -> Reply {
    let asked = request.read()?;
    if let Some(known) = KNOWN.lock().as_mut() {
        known.remove(&asked.resource);
    }
    DONE
}

fn lens(texture: &Texture) -> (u32, u32) {
    (texture.runtime.len() as u32, texture.driver.len() as u32)
}

pub(crate) fn describe(request: User<Describe>) -> Reply {
    let mut asked = request.read()?;
    let found = Shared::<SharedMemory>::behind(asked.handle)?;
    asked.describe(&found.texture)?;
    request.write(asked)?;
    DONE
}

impl Describe {
    fn describe(&mut self, texture: &Texture) -> Result<(), NtStatus> {
        let (runtime, driver) = lens(texture);
        if self.runtime_data != 0 {
            give(&texture.runtime, self.runtime_data, self.runtime_data_len)?;
        }
        self.runtime_data_len = runtime;
        self.driver_data_len = driver;
        self.all_driver_data_len = 0;
        self.count = 1;
        Ok(())
    }
}

fn give(data: &[u8], to: u64, room: u32) -> Result<(), NtStatus> {
    if (room as usize) < data.len() {
        return Err(NtStatus::BUFFER_TOO_SMALL);
    }
    if data.is_empty() {
        return Ok(());
    }
    copy_out(to, data)
}

pub(crate) fn describe_numbered(request: User<primary::Describe>) -> Reply {
    let mut asked = request.read()?;
    let Some(found) = Shared::<SharedMemory>::from_number(asked.shared) else {
        return primary::describe(request);
    };
    let (runtime, driver) = lens(&found.texture);
    if asked.runtime_data != 0 {
        give(
            &found.texture.runtime,
            asked.runtime_data,
            asked.runtime_data_len,
        )?;
    }
    asked.runtime_data_len = runtime;
    asked.driver_data_len = driver;
    asked.all_driver_data_len = 0;
    asked.allocation_count = 1;
    request.write(asked)?;
    DONE
}

pub(crate) fn open(request: User<Open>) -> Reply {
    let mut asked = request.read()?;
    let found = Shared::<SharedMemory>::behind(asked.handle)?;
    let texture = &found.texture;
    give(&texture.runtime, asked.runtime_data, asked.runtime_data_len)?;
    give(&texture.driver, asked.driver_data, asked.driver_data_len)?;
    asked.all_driver_data_len = 0;
    asked.turns = match found.turns() {
        Some(turns) => {
            turns.keep_first(&read_all(asked.turns_data, asked.turns_data_len)?);
            know(Known::Turns(turns.hold()))
        }
        None => 0,
    };
    asked.fence = 0;
    asked.resource = know(Known::Texture(found.hold()));
    User::<u32>::new(asked.allocations).write(asked.resource)?;
    request.write(asked)?;
    DONE
}

pub(crate) fn open_numbered(request: User<primary::Open>) -> Reply {
    let mut asked = request.read()?;
    let Some(found) = Shared::<SharedMemory>::from_number(asked.shared) else {
        return primary::open(request);
    };
    let texture = &found.texture;
    give(&texture.runtime, asked.runtime_data, asked.runtime_data_len)?;
    give(&texture.driver, asked.driver_data, asked.driver_data_len)?;
    asked.all_driver_data_len = 0;
    asked.resource = know(Known::Texture(found.hold()));
    User::<u32>::new(asked.allocations).write(asked.resource)?;
    request.write(asked)?;
    DONE
}

pub(crate) fn share(
    numbers: &[u32],
    attributes: User<ObjectAttributes>,
    access: u32,
    handle: User<Handle>,
) -> Result<bool, NtStatus> {
    let Some(memory) = numbers.iter().find_map(|number| memory(*number)) else {
        return Ok(false);
    };
    if let Some(turns) = numbers.iter().find_map(|number| turns(*number).ok()) {
        memory.share_turns(turns);
    }
    handle.write(memory.open_as(attributes, access)?)?;
    Ok(true)
}

pub(crate) fn open_named<T: Shareable>(request: User<OpenByName>) -> Reply {
    let mut asked = request.read()?;
    let object = ObjectRef::named_at(asked.attributes)?;
    Shared::<T>::from_object(&object).ok_or(NtStatus::OBJECT_TYPE_MISMATCH)?;
    asked.handle = object.open(asked.access);
    request.write(asked)?;
    DONE
}

pub(crate) fn open_bundle(_request: User<OpenByName>) -> Reply {
    Err(NtStatus::OBJECT_TYPE_MISMATCH)
}

impl Data {
    fn read(at: u64) -> Result<Vec<u8>, NtStatus> {
        let data = User::<Self>::new(at).read()?;
        read_all(data.address, data.len)
    }
}

fn data_after<T>(request: User<T>) -> u64 {
    request.byte_offset(size_of::<T>()).address()
}

fn make_turns(request: User<CreateTurns>, data: &[u8]) -> Reply {
    let mut asked = request.read()?;
    let made = Shared::new(|| Turns::new(asked.key, data.to_vec()));
    asked.number = made.number();
    asked.turns = know(Known::Turns(made.hold()));
    request.write(asked)?;
    DONE
}

pub(crate) fn create_turns(request: User<CreateTurns>) -> Reply {
    make_turns(request, &[])
}

pub(crate) fn create_turns_with_data(request: User<CreateTurns>) -> Reply {
    make_turns(request, &Data::read(data_after(request))?)
}

pub(crate) fn open_turns(request: User<OpenTurns>) -> Reply {
    let mut asked = request.read()?;
    let found = Shared::<Turns>::from_number(asked.number);
    let found = found.ok_or(NtStatus::INVALID_PARAMETER)?;
    asked.turns = know(Known::Turns(found.hold()));
    request.write(asked)?;
    DONE
}

pub(crate) fn open_turns_with_data(request: User<OpenTurns>) -> Reply {
    open_turns(request)?;
    turns(request.read()?.turns)?.keep_first(&Data::read(data_after(request))?);
    DONE
}

pub(crate) fn destroy_turns(request: User<u32>) -> Reply {
    if let Some(known) = KNOWN.lock().as_mut() {
        known.remove(&request.read()?);
    }
    DONE
}

pub(crate) fn take_turn(request: User<Take>) -> Reply {
    const PER_SECOND: u64 = 10_000_000;
    let mut asked = request.read()?;
    let patience = match asked.patience.given() {
        None => None,
        Some(patience) => {
            let relative = patience.read()?.min(0).unsigned_abs();
            Some(Duration::new(
                relative / PER_SECOND,
                (relative % PER_SECOND) as u32 * 100,
            ))
        }
    };
    let turns = turns(asked.turns)?;
    if !turns.take(asked.key, patience) {
        return Ok(NtStatus::TIMEOUT);
    }
    asked.fence = turns.fence();
    request.write(asked)?;
    DONE
}

pub(crate) fn take_turn_with_data(request: User<Take>) -> Reply {
    let taken = take_turn(request)?;
    if taken == NtStatus::SUCCESS {
        let data = User::<Data>::new(data_after(request)).read()?;
        let mut kept = turns(request.read()?.turns)?.data();
        kept.resize(data.len as usize, 0);
        give(&kept, data.address, data.len)?;
    }
    Ok(taken)
}

fn end_turn(request: User<Leave>, data: Option<Vec<u8>>) -> Reply {
    let asked = request.read()?;
    let turns = turns(asked.turns)?;
    turns.note(asked.fence, data);
    if turns.leave(asked.key) {
        DONE
    } else {
        Err(NtStatus::INVALID_PARAMETER)
    }
}

pub(crate) fn leave_turn(request: User<Leave>) -> Reply {
    end_turn(request, None)
}

pub(crate) fn leave_turn_with_data(request: User<Leave>) -> Reply {
    end_turn(request, Some(Data::read(data_after(request))?))
}

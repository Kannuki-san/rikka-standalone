use rikka_nt_abi::NtStatus;
use rikka_nt_com::{Foreign, Guid, HResult, Outcome, Scratch};
use rikka_nt_kernel::subsystem::{User, Width, call_function, library_import};

use crate::library::NAME;

const GET_NUMBER: usize = 7;
const GET_LONG: usize = 8;
const GET_IDENTIFIER: usize = 10;
const GET_BLOB_LEN: usize = 14;
const GET_BLOB: usize = 15;
const SET_NUMBER: usize = 21;
const SET_LONG: usize = 22;
const SET_IDENTIFIER: usize = 24;
const SET_BLOB: usize = 26;
const COPY_ALL: usize = 32;
const GET_TIME: usize = 35;
const SET_TIME: usize = 36;
const GET_DURATION: usize = 37;
const SET_DURATION: usize = 38;
const GET_BUFFER: usize = 40;
const JOIN_BUFFERS: usize = 41;
const LOCK: usize = 3;
const UNLOCK: usize = 4;
const SET_LEN: usize = 6;

const CREATE_ATTRIBUTES: &str = "MFCreateAttributes";
const CREATE_TYPE: &str = "MFCreateMediaType";
pub(crate) const CREATE_ALLOCATOR: &str = "MFCreateVideoSampleAllocatorEx";
pub(crate) const PLATFORM: (&str, &[&str]) = (
    "mfplat.dll",
    &[CREATE_ATTRIBUTES, CREATE_TYPE, CREATE_ALLOCATOR],
);

#[derive(Debug)]
pub(crate) struct Held(Option<Foreign>);

impl Held {
    pub(crate) fn new(address: u64) -> Outcome<Self> {
        if address == 0 {
            return Err(HResult::POINTER);
        }
        Ok(Self(Some(Foreign::new(address)?)))
    }

    pub(crate) fn adopt(address: u64) -> Self {
        Self(Some(Foreign::adopt(address)))
    }

    pub(crate) fn address(&self) -> u64 {
        self.0.as_ref().map_or(0, Foreign::address)
    }

    pub(crate) fn tell(&self, method: usize, arguments: &[u64]) -> Outcome<u32> {
        let object = self.0.as_ref().ok_or(HResult::POINTER)?;
        Ok(object.call(method, arguments)?)
    }

    pub(crate) fn call(&self, method: usize, arguments: &[u64]) -> Outcome {
        match HResult(self.tell(method, arguments)?) {
            result if result.is_failure() => Err(result),
            result => Ok(result),
        }
    }

    pub(crate) fn made(make: impl FnOnce(u64) -> Outcome) -> Outcome<Self> {
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 8])?;
        let result = make(at)?;
        if result.is_failure() {
            return Err(result);
        }
        match Width::of_process().read(at)? {
            0 => Err(HResult::POINTER),
            object => Ok(Self::adopt(object)),
        }
    }

    pub(crate) fn get_with(
        &self,
        method: usize,
        arguments: impl FnOnce(u64) -> Vec<u64>,
    ) -> Outcome<Self> {
        Self::made(|to| self.call(method, &arguments(to)))
    }

    pub(crate) fn query(&self, id: &Guid) -> Outcome<Self> {
        const QUERY: usize = 0;
        let scratch = Scratch::new()?;
        let id = scratch.put(&id.0)?;
        self.get_with(QUERY, |to| vec![id, to])
    }

    pub(crate) fn get(&self, method: usize) -> Outcome<Self> {
        self.get_with(method, |to| vec![to])
    }

    pub(crate) fn give(&self, to: User<u64>) -> Outcome {
        let another = Foreign::new(self.address())?;
        Width::of_process().write(to.address(), another.address())?;
        Ok(HResult::OK)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(object) = self.0.take() {
            object.release();
        }
    }
}

pub(crate) fn long(value: u64) -> Vec<u64> {
    match Width::of_process() {
        Width::Wide => vec![value],
        Width::Narrow => vec![value & 0xffff_ffff, value >> 32],
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Value {
    Number(u32),
    Long(u64),
    Identifier(Guid),
    Bytes(Vec<u8>),
}

pub(crate) fn pair(high: u32, low: u32) -> Value {
    Value::Long(u64::from(high) << 32 | u64::from(low))
}

pub(crate) fn halves(pair: u64) -> (u32, u32) {
    ((pair >> 32) as u32, pair as u32)
}

#[derive(Debug)]
pub(crate) struct Attributes(pub(crate) Held);

impl Attributes {
    fn create(function: &str, arguments: &[u64]) -> Outcome<Self> {
        let function = library_import(NAME, function).ok_or(HResult::FAILED)?;
        Held::made(|to| {
            let arguments: Vec<_> = std::iter::once(&to).chain(arguments).copied().collect();
            Ok(HResult(call_function(function, &arguments)? as u32))
        })
        .map(Self)
    }

    pub(crate) fn new() -> Outcome<Self> {
        const ROOM: u64 = 4;
        Self::create(CREATE_ATTRIBUTES, &[ROOM])
    }

    pub(crate) fn new_type(values: &[(Guid, Value)]) -> Outcome<Self> {
        let made = Self::create(CREATE_TYPE, &[])?;
        for (key, value) in values {
            made.set(key, value)?;
        }
        Ok(made)
    }

    pub(crate) fn copied(&self) -> Outcome<Self> {
        let made = Self::new_type(&[])?;
        self.0.call(COPY_ALL, &[made.0.address()])?;
        Ok(made)
    }

    pub(crate) fn set(&self, key: &Guid, value: &Value) -> Outcome {
        let scratch = Scratch::new()?;
        let key = scratch.put(&key.0)?;
        let at = scratch.slot::<[u8; 16]>(1);
        match value {
            Value::Number(number) => self.0.call(SET_NUMBER, &[key, (*number).into()]),
            Value::Long(number) => {
                let arguments = [vec![key], long(*number)].concat();
                self.0.call(SET_LONG, &arguments)
            }
            Value::Identifier(identifier) => {
                at.write(identifier.0)?;
                self.0.call(SET_IDENTIFIER, &[key, at.address()])
            }
            Value::Bytes(bytes) => {
                at.cast::<u8>().write_all(bytes)?;
                self.0
                    .call(SET_BLOB, &[key, at.address(), bytes.len() as u64])
            }
        }
    }

    fn read<T: rikka_nt_abi::Plain>(&self, method: usize, key: &Guid) -> Option<T> {
        let scratch = Scratch::new().ok()?;
        let key = scratch.put(&key.0).ok()?;
        let at = scratch.slot::<[u8; 16]>(1);
        self.0.call(method, &[key, at.address()]).ok()?;
        at.cast().read().ok()
    }

    pub(crate) fn number(&self, key: &Guid) -> Option<u32> {
        self.read(GET_NUMBER, key)
    }

    pub(crate) fn long(&self, key: &Guid) -> Option<u64> {
        self.read(GET_LONG, key)
    }

    pub(crate) fn identifier(&self, key: &Guid) -> Option<Guid> {
        self.read(GET_IDENTIFIER, key)
    }

    pub(crate) fn bytes(&self, key: &Guid) -> Option<Vec<u8>> {
        let len: u32 = self.read(GET_BLOB_LEN, key)?;
        let scratch = Scratch::new().ok()?;
        let key = scratch.put(&key.0).ok()?;
        let at = scratch.slot::<[u8; 16]>(1);
        let room = Scratch::LEN - 16;
        if len as usize > room {
            tracing::debug!(len, "description of a stream is too long");
            return None;
        }
        self.0
            .call(GET_BLOB, &[key, at.address(), room as u64, 0])
            .ok()?;
        at.cast().read_all(len as usize).ok()
    }
}

#[derive(Debug)]
pub(crate) struct Sample(pub(crate) Attributes);

impl Sample {
    pub(crate) fn new(address: u64) -> Outcome<Self> {
        Held::new(address).map(|held| Self(Attributes(held)))
    }

    fn time_of(&self, method: usize) -> Option<i64> {
        let scratch = Scratch::new().ok()?;
        let at = scratch.put(&[0; 8]).ok()?;
        self.0.0.call(method, &[at]).ok()?;
        User::new(at).read().ok()
    }

    pub(crate) fn time(&self) -> Option<i64> {
        self.time_of(GET_TIME)
    }

    pub(crate) fn duration(&self) -> Option<i64> {
        self.time_of(GET_DURATION)
    }

    pub(crate) fn place(&self, time: i64, duration: i64) -> Outcome {
        self.0.0.call(SET_TIME, &long(time as u64))?;
        self.0.0.call(SET_DURATION, &long(duration as u64))
    }

    pub(crate) fn memory(&self) -> Outcome<Memory> {
        const FIRST: u64 = 0;
        self.0
            .0
            .get_with(GET_BUFFER, |to| vec![FIRST, to])
            .map(Memory)
    }

    pub(crate) fn bytes(&self) -> Outcome<Vec<u8>> {
        Memory::of(self)?.bytes()
    }

    pub(crate) fn fill(
        &self,
        len: usize,
        write: impl FnOnce(User<u8>) -> Result<(), NtStatus>,
    ) -> Outcome {
        Memory::of(self)?.fill(len, write)
    }
}

#[derive(Debug)]
pub(crate) struct Memory(Held);

impl Memory {
    fn of(sample: &Sample) -> Outcome<Self> {
        sample.0.0.get(JOIN_BUFFERS).map(Self)
    }

    pub(crate) fn object(&self) -> &Held {
        &self.0
    }

    fn lock(&self) -> Outcome<(User<u8>, usize, usize)> {
        let scratch = Scratch::new()?;
        let at = scratch.put(&[0; 16])?;
        self.0.call(LOCK, &[at, at + 8, at + 12])?;
        let memory = Width::of_process().read(at)?;
        let [room, len]: [u32; 2] = User::new(at + 8).read()?;
        Ok((User::new(memory), room as usize, len as usize))
    }

    fn unlock(&self) -> Outcome {
        self.0.call(UNLOCK, &[])
    }

    pub(crate) fn set_len(&self, len: usize) -> Outcome {
        self.0.call(SET_LEN, &[len as u64])
    }

    pub(crate) fn bytes(&self) -> Outcome<Vec<u8>> {
        let (at, _, len) = self.lock()?;
        let bytes = at.read_all(len);
        self.unlock()?;
        Ok(bytes?)
    }

    pub(crate) fn fill(
        &self,
        len: usize,
        write: impl FnOnce(User<u8>) -> Result<(), NtStatus>,
    ) -> Outcome {
        let (at, room, _) = self.lock()?;
        let written = if len > room { None } else { Some(write(at)) };
        self.unlock()?;
        written.ok_or(crate::result::BUFFER_TOO_SMALL)??;
        self.set_len(len)
    }
}

use std::marker::PhantomData;
use std::sync::OnceLock;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{
    Argument, IS_ARRAY_OF_OBJECTS, Protect, User, Width, allocate, call_function, copy_out,
};
use rikka_sync::Mutex;

use super::slot::SLOT_LEN;

fn width() -> Width {
    static WIDTH: OnceLock<Width> = OnceLock::new();
    *WIDTH.get_or_init(Width::of_process)
}

fn pointer_len() -> u64 {
    width().slot(0, 1)
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Fields {
    base: u64,
    at: u64,
}

impl Fields {
    pub(in crate::driver) const fn new(at: u64) -> Self {
        Self { base: at, at }
    }

    pub(in crate::driver) fn word(&mut self) -> Result<u32, NtStatus> {
        let [word] = self.words()?;
        Ok(word)
    }

    pub(in crate::driver) fn words<const N: usize>(&mut self) -> Result<[u32; N], NtStatus> {
        const LEN: u64 = 4;
        let mut words = [0; N];
        for word in &mut words {
            *word = User::new(self.at).read()?;
            self.at += LEN;
        }
        Ok(words)
    }

    fn align(&mut self) {
        let offset = (self.at - self.base).next_multiple_of(pointer_len());
        self.at = self.base + offset;
    }

    pub(in crate::driver) fn skip_pointer(&mut self) -> u64 {
        self.align();
        let at = self.at;
        self.at += pointer_len();
        at
    }

    pub(in crate::driver) fn pointer(&mut self) -> Result<u64, NtStatus> {
        width().read(self.skip_pointer())
    }

    fn align_long(&mut self) {
        const LEN: u64 = 8;
        self.at = self.base + (self.at - self.base).next_multiple_of(LEN);
    }

    pub(in crate::driver) fn long(&mut self) -> Result<i64, NtStatus> {
        self.align_long();
        let [low, high] = self.words()?;
        Ok((u64::from(high) << 32 | u64::from(low)).cast_signed())
    }

    pub(in crate::driver) fn finish_long(&mut self) {
        self.align_long();
    }

    pub(in crate::driver) fn finish(&mut self) {
        self.align();
    }

    pub(in crate::driver) const fn place(&self) -> u64 {
        self.at
    }
}

pub(in crate::driver) trait Field: Sized {
    fn read(fields: &mut Fields) -> Result<Self, NtStatus>;
}

impl Field for u32 {
    fn read(fields: &mut Fields) -> Result<Self, NtStatus> {
        fields.word()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::driver) struct Address(pub(in crate::driver) u64);

impl Field for Address {
    fn read(fields: &mut Fields) -> Result<Self, NtStatus> {
        fields.pointer().map(Self)
    }
}

impl<T: Field, const N: usize> Field for [T; N] {
    fn read(fields: &mut Fields) -> Result<Self, NtStatus> {
        let mut parts = [const { None }; N];
        for part in &mut parts {
            *part = Some(T::read(fields)?);
        }
        parts
            .into_iter()
            .collect::<Option<Vec<T>>>()
            .and_then(|parts| parts.try_into().ok())
            .ok_or(NtStatus::UNSUCCESSFUL)
    }
}

macro_rules! requests {
    ($($(#[$note:meta])* $name:ident { $($field:ident: $kind:ty,)* })*) => {
        $(
            $(#[$note])*
            #[derive(Clone, Copy, Debug)]
            #[allow(dead_code, reason = "a request is read as a whole")]
            pub(crate) struct $name {
                $(pub(crate) $field: $kind,)*
            }

            impl crate::driver::fields::Field for $name {
                fn read(
                    fields: &mut crate::driver::fields::Fields,
                ) -> Result<Self, rikka_nt_abi::NtStatus> {
                    Ok(Self {
                        $($field: crate::driver::fields::Field::read(fields)?,)*
                    })
                }
            }
        )*
    };
}

pub(crate) use requests;

pub(in crate::driver) struct Request<T> {
    address: u64,
    kind: PhantomData<fn() -> T>,
}

impl<T> Clone for Request<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Request<T> {}

impl<T> Argument for Request<T> {
    fn from_raw(address: u64) -> Self {
        Self::new(address)
    }
}

impl<T> Request<T> {
    pub(in crate::driver) const fn new(address: u64) -> Self {
        Self {
            address,
            kind: PhantomData,
        }
    }

    pub(in crate::driver) fn given(self) -> Option<Self> {
        (self.address != 0).then_some(self)
    }
}

impl<T: Field> Request<T> {
    pub(in crate::driver) fn read(self) -> Result<T, NtStatus> {
        T::read(&mut Fields::new(self.address))
    }

    pub(in crate::driver) fn read_all(self, count: usize) -> Result<Vec<T>, NtStatus> {
        let mut fields = Fields::new(self.address);
        (0..count)
            .map(|_| {
                let one = T::read(&mut fields)?;
                fields.align();
                Ok(one)
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::driver) struct Handles(u64);

impl Argument for Handles {
    fn from_raw(address: u64) -> Self {
        Self(address)
    }
}

impl Handles {
    pub(in crate::driver) const fn new(address: u64) -> Self {
        Self(address)
    }

    pub(in crate::driver) fn get(self, index: usize) -> Option<u64> {
        if self.0 == 0 {
            return None;
        }
        if self.0 & IS_ARRAY_OF_OBJECTS != 0 {
            return Some((self.0 & !IS_ARRAY_OF_OBJECTS) + SLOT_LEN * index as u64);
        }
        read_table(self.0, index).ok()
    }
}

pub(in crate::driver) fn write_pointer(at: u64, pointer: u64) -> Result<(), NtStatus> {
    width().write(at, pointer)
}

pub(in crate::driver) fn write_table(at: u64, functions: &[u64]) -> Result<(), NtStatus> {
    for (index, function) in functions.iter().enumerate() {
        width().write(width().slot(at, index), *function)?;
    }
    Ok(())
}

pub(in crate::driver) fn read_table(at: u64, index: usize) -> Result<u64, NtStatus> {
    width().read(width().slot(at, index))
}

#[derive(Debug, Default)]
pub(in crate::driver) struct Record(Vec<u8>);

impl Record {
    pub(in crate::driver) fn word(mut self, word: u32) -> Self {
        self.0.extend(word.to_le_bytes());
        self
    }

    pub(in crate::driver) fn pointer(mut self, pointer: u64) -> Self {
        self.align();
        width().append(&mut self.0, pointer);
        self
    }

    pub(in crate::driver) fn zeros(mut self, len: usize) -> Self {
        self.0.resize(self.0.len() + len, 0);
        self
    }

    pub(in crate::driver) fn up_to(mut self, len: usize) -> Self {
        self.0.resize(len, 0);
        self
    }

    fn align(&mut self) {
        let len = self.0.len().next_multiple_of(pointer_len() as usize);
        self.0.resize(len, 0);
    }

    pub(in crate::driver) fn next_pointer(&self) -> u64 {
        (self.0.len() as u64).next_multiple_of(pointer_len())
    }

    pub(in crate::driver) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Debug)]
pub(in crate::driver) struct Mailbox(Mutex<u64>);

impl Mailbox {
    pub(in crate::driver) fn new() -> Result<Self, NtStatus> {
        const LEN: usize = 0x1000;
        let page = allocate(LEN, Protect::READ_WRITE)?;
        Ok(Self(Mutex::new(page.start as u64)))
    }

    pub(in crate::driver) fn send(
        &self,
        function: u64,
        device: u64,
        request: &Record,
    ) -> Result<u32, NtStatus> {
        let page = self.0.lock();
        copy_out(*page, request.bytes())?;
        call_function(function, &[device, *page]).map(|answer| answer as u32)
    }

    pub(in crate::driver) fn exchange<R>(
        &self,
        function: u64,
        device: u64,
        request: impl FnOnce(u64) -> Record,
        read: impl FnOnce(u64) -> Result<R, NtStatus>,
    ) -> Result<R, NtStatus> {
        let page = self.0.lock();
        copy_out(*page, request(*page).bytes())?;
        match call_function(function, &[device, *page])? as u32 {
            0 => read(*page),
            _ => Err(NtStatus::UNSUCCESSFUL),
        }
    }

    pub(in crate::driver) fn create_context(
        &self,
        device: u64,
        callbacks: u64,
    ) -> Result<u64, NtStatus> {
        const CREATE_CONTEXT: usize = 14;
        const ONE_ENGINE: u32 = 1;
        const REST: usize = 64;
        let request = Record::default()
            .word(0)
            .word(ONE_ENGINE)
            .word(0)
            .pointer(0)
            .word(0);
        let context_at = request.next_pointer();
        let request = request.pointer(0).zeros(REST);
        let create = read_table(callbacks, CREATE_CONTEXT)?;
        let made = self.send(create, device, &request)?;
        if made != 0 {
            tracing::warn!(made = format_args!("{made:#x}"), "no context");
        }
        Fields::new(*self.0.lock() + context_at).pointer()
    }
}

use std::fmt;
use std::mem::ManuallyDrop;
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::reader::Reader;
use crate::remote::Remote;
use crate::writer::Writer;

const fn special(letters: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*letters)
}
pub(crate) const PING: u32 = special(b"_PNG");
pub(crate) const INTERFACE: u32 = special(b"_NTF");

/// Who may call an object, which Android checks when it is handed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Stability {
    Undeclared = 0,
    Vendor = 0b00_0011,
    System = 0b00_1100,
    /// Parts of both kinds.
    Interface = 0b11_1111,
}

impl Stability {
    pub(crate) fn from_code(code: i32) -> Self {
        match code {
            0b00_0011 => Self::Vendor,
            0b00_1100 => Self::System,
            0b11_1111 => Self::Interface,
            _ => Self::Undeclared,
        }
    }
}

/// Who calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caller {
    /// The process, or 0 if nobody waits for an answer.
    pub process: i32,
    pub user: u32,
}

impl Caller {
    /// This process itself.
    #[must_use]
    pub fn own() -> Self {
        Self {
            process: std::process::id() as i32,
            user: unsafe { libc::geteuid() },
        }
    }
}

/// A call to an object of this process.
#[derive(Debug)]
pub struct Call {
    pub code: u32,
    pub caller: Caller,
    pub is_one_way: bool,
    pub data: Reader,
}

/// Something other processes can call.
pub trait Object: Send + Sync + 'static {
    /// The name of the interface it answers.
    fn descriptor(&self) -> &str;

    /// Answers a call. The parcel begins with the name of the interface the
    /// caller means, and the answer with its status.
    fn transact(&self, call: Call) -> Result<Writer>;

    /// How far it may be handed on.
    fn stability(&self) -> Stability {
        Stability::System
    }
}

struct Node {
    object: Box<dyn Object>,
}

/// An object of this process.
#[derive(Clone)]
pub struct Local(Arc<Node>);

impl Local {
    /// Makes an object callable.
    #[must_use]
    pub fn new(object: impl Object) -> Self {
        Self(Arc::new(Node {
            object: Box::new(object),
        }))
    }

    pub(crate) fn address(&self) -> u64 {
        Arc::as_ptr(&self.0) as u64
    }

    pub(crate) unsafe fn from_address(address: u64) -> Self {
        let node = ManuallyDrop::new(unsafe { Arc::from_raw(address as *const Node) });
        Self(Arc::clone(&node))
    }

    pub(crate) unsafe fn acquire(address: u64) {
        unsafe { Arc::increment_strong_count(address as *const Node) };
    }

    pub(crate) unsafe fn release(address: u64) {
        unsafe { Arc::decrement_strong_count(address as *const Node) };
    }

    pub(crate) fn answer(&self, call: Call) -> Result<Writer> {
        match call.code {
            PING => Ok(Writer::new()),
            INTERFACE => {
                let mut answer = Writer::new();
                answer.string(self.0.object.descriptor());
                Ok(answer)
            }
            _ => self.0.object.transact(call),
        }
    }
}

impl fmt::Debug for Local {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Local")
            .field(&self.0.object.descriptor())
            .finish()
    }
}

/// An object that can be called, wherever it lives.
#[derive(Clone, Debug)]
pub enum Binder {
    Local(Local),
    Remote(Remote),
}

impl Binder {
    /// Makes an object of this process callable.
    #[must_use]
    pub fn new(object: impl Object) -> Self {
        Self::Local(Local::new(object))
    }

    pub(crate) fn stability(&self) -> Stability {
        match self {
            Self::Local(local) => local.0.object.stability(),
            Self::Remote(remote) => remote.stability(),
        }
    }

    /// Calls the object and waits for its answer, which begins with a status.
    pub fn call(&self, code: u32, data: Writer) -> Result<Reader> {
        match self {
            Self::Local(local) => {
                let answer = local.answer(Call {
                    code,
                    caller: Caller::own(),
                    is_one_way: false,
                    data: Reader::from(data),
                });
                match answer {
                    Ok(answer) => Ok(Reader::from(answer)),
                    Err(error @ (Error::UnknownTransaction(_) | Error::Dead)) => Err(error),
                    Err(error) => {
                        let mut answer = Writer::new();
                        answer.status(Some(&error));
                        Ok(Reader::from(answer))
                    }
                }
            }
            Self::Remote(remote) => remote.call(code, data),
        }
    }

    /// Calls the object without waiting.
    pub fn notify(&self, code: u32, data: Writer) -> Result<()> {
        match self {
            Self::Local(_) => self.call(code, data).map(|_| ()),
            Self::Remote(remote) => remote.notify(code, data),
        }
    }

    /// Whether others hold the object too: another process, or a parcel on its
    /// way there.
    #[must_use]
    pub fn is_shared(&self) -> bool {
        match self {
            Self::Local(local) => Arc::strong_count(&local.0) > 1,
            Self::Remote(_) => true,
        }
    }

    /// Whether the process of the object still answers.
    pub fn is_alive(&self) -> bool {
        self.call(PING, Writer::new()).is_ok()
    }
}

impl PartialEq for Binder {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(one), Self::Local(other)) => Arc::ptr_eq(&one.0, &other.0),
            (Self::Remote(one), Self::Remote(other)) => one == other,
            _ => false,
        }
    }
}

impl Eq for Binder {}

impl std::hash::Hash for Binder {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match self {
            Self::Local(local) => local.address().hash(state),
            Self::Remote(remote) => remote.handle().hash(state),
        }
    }
}

use std::any::Any;
use std::collections::HashMap;
use std::io;
use std::marker::PhantomData;
use std::os::fd::{AsFd as _, OwnedFd};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes};
use rikka_nt_kernel::subsystem::{ObjectRef, User, close_handle};
use rikka_nt_shared::{Condvar, Descriptor, Mutex, MutexGuard, OnceLock, Private};

use crate::allocation::Texture;

/// Something programs share, which the graphics kernel calls `KIND`.
pub trait Shareable: Send + Sync + 'static {
    const KIND: &'static str;
}

type Numbers = Mutex<(HashMap<u32, Weak<dyn Any + Send + Sync>>, u32)>;

static NUMBERS: OnceLock<&'static Numbers> = OnceLock::new();

pub(crate) fn prepare() {
    numbers();
}

fn numbers() -> &'static Numbers {
    const FIRST: u32 = 0x4010_0002;
    NUMBERS.get_or_init(|| {
        let _shared = Private::leave();
        Box::leak(Box::new(Mutex::new((HashMap::new(), FIRST))))
    })
}

/// Something shared, for as long as anybody has this. Processes keep it by
/// what [`Shared::hold`] gives, as nothing drops this one when they end.
#[derive(Debug)]
pub struct Shared<T>(Arc<T>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// Keeps something shared for the process: by a handle of the kernel, which
/// closes that however the process ends.
#[derive(Debug)]
pub struct Held<T> {
    handle: Handle,
    kind: PhantomData<fn() -> T>,
}

impl<T: Shareable> Held<T> {
    #[must_use]
    pub fn get(&self) -> Option<Shared<T>> {
        Shared::from_handle(self.handle)
    }
}

impl<T> Drop for Held<T> {
    fn drop(&mut self) {
        if let Err(status) = close_handle(self.handle) {
            tracing::warn!(%status, "failed to give up something shared");
        }
    }
}

impl<T: Shareable> Shared<T> {
    #[must_use]
    pub fn hold(&self) -> Held<T> {
        const ALL_ACCESS: u32 = 0x001f_0001;
        Held {
            handle: self.open(ALL_ACCESS),
            kind: PhantomData,
        }
    }

    /// Makes something where every process of the session sees it.
    pub fn new(make: impl FnOnce() -> T) -> Self {
        let _shared = Private::leave();
        Self(Arc::new(make()))
    }

    /// What a handle of the calling program means.
    #[must_use]
    pub fn from_handle(handle: Handle) -> Option<Self> {
        Self::behind(handle).ok()
    }

    pub(crate) fn behind(handle: Handle) -> Result<Self, NtStatus> {
        Self::from_object(&ObjectRef::from_handle(handle)?).ok_or(NtStatus::OBJECT_TYPE_MISMATCH)
    }

    /// What a name means that a program gave to it.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::from_object(&ObjectRef::named(&full_name(name)).ok()?)
    }

    pub(crate) fn from_object(object: &ObjectRef) -> Option<Self> {
        object.downcast::<T>().map(Self)
    }

    /// What a number means that is the same for all programs.
    #[must_use]
    pub fn from_number(number: u32) -> Option<Self> {
        let known = numbers().lock().0.get(&number)?.upgrade()?;
        known.downcast().ok().map(Self)
    }

    /// Makes a number for it that is the same for all programs.
    #[must_use]
    pub fn number(&self) -> u32 {
        const STEP: u32 = 0x40;
        let _shared = Private::leave();
        let own: Arc<dyn Any + Send + Sync> = self.0.clone();
        let own = Arc::downgrade(&own);
        let mut numbers = numbers().lock();
        let (known, next) = &mut *numbers;
        if let Some((number, _)) = known.iter().find(|(_, other)| other.ptr_eq(&own)) {
            return *number;
        }
        known.retain(|_, other| other.strong_count() != 0);
        let number = *next;
        *next += STEP;
        known.insert(number, own);
        number
    }

    /// Where it lies, which tells it from others of its kind.
    #[must_use]
    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    /// Hands out a handle of the calling program.
    #[must_use]
    pub fn open(&self, access: u32) -> Handle {
        let object = {
            let _shared = Private::leave();
            ObjectRef::new(T::KIND, self.0.clone())
        };
        object.open(access)
    }

    /// Hands out a handle, and has others find it by a name.
    ///
    /// # Errors
    ///
    /// Fails when something else has the name.
    pub fn open_named(&self, name: &str, access: u32) -> Result<Handle, NtStatus> {
        let object = {
            let _shared = Private::leave();
            ObjectRef::new_named(T::KIND, self.0.clone(), &full_name(name))?
        };
        Ok(object.open(access))
    }

    pub(crate) fn open_as(
        &self,
        attributes: User<ObjectAttributes>,
        access: u32,
    ) -> Result<Handle, NtStatus> {
        let object = {
            let _shared = Private::leave();
            ObjectRef::new_at(T::KIND, self.0.clone(), attributes)?
        };
        Ok(object.open(access))
    }
}

fn full_name(name: &str) -> String {
    const FOLDER: &str = "\\Sessions\\1\\BaseNamedObjects\\";
    format!("{FOLDER}{name}")
}

/// Memory of the graphics processor.
#[derive(Debug, Default)]
pub struct SharedMemory {
    backing: OnceLock<Backing>,
    order: OnceLock<Order>,
    turns: OnceLock<Shared<Turns>>,
    pub(crate) texture: Texture,
}

impl Shareable for SharedMemory {
    const KIND: &'static str = "DxgkSharedResource";
}

/// Memory as the driver of the host hands it on.
#[derive(Debug)]
pub struct Backing {
    file: Descriptor,
    pub len: u64,
    /// Which of the kinds of memory of the processor it is.
    pub kind: u32,
    /// Whether it was made for one image alone.
    pub is_whole: bool,
}

impl Backing {
    #[must_use]
    pub fn new(file: OwnedFd, len: u64, kind: u32, is_whole: bool) -> Self {
        Self {
            file: file.into(),
            len,
            kind,
            is_whole,
        }
    }

    /// A file of the memory for the driver to keep.
    ///
    /// # Errors
    ///
    /// Fails when the process that made it is gone with it, or there are too
    /// many files.
    pub fn file(&self) -> io::Result<OwnedFd> {
        self.file.get()?.try_clone_to_owned()
    }
}

impl SharedMemory {
    #[must_use]
    pub fn new(backing: Backing) -> Self {
        Self {
            backing: backing.into(),
            ..Self::default()
        }
    }

    pub(crate) fn described(texture: Texture) -> Self {
        Self {
            texture,
            ..Self::default()
        }
    }

    pub(crate) fn provide(&self, backing: Backing, order: Option<Order>) {
        let _shared = Private::leave();
        if self.backing.set(backing).is_err() {
            tracing::warn!("shared memory was there already");
        }
        if let Some(order) = order {
            let _ = self.order.set(order);
        }
    }

    pub fn backing(&self) -> Option<&Backing> {
        self.backing.get()
    }

    /// What keeps the uses of the memory in order, where programs leave that to
    /// the system.
    pub fn order(&self) -> Option<&Order> {
        self.order.get()
    }

    /// What programs take turns at the memory by, if they do.
    #[must_use]
    pub fn turns(&self) -> Option<&Shared<Turns>> {
        self.turns.get()
    }

    pub(crate) fn share_turns(&self, turns: Shared<Turns>) {
        let _ = self.turns.set(turns);
    }
}

/// Keeps the uses of shared memory in the order they are handed over in,
/// whichever program or device they are of.
///
/// Every use waits on the processor for the one before, by a timeline all of
/// them have.
#[derive(Debug)]
pub struct Order {
    timeline: SharedSignal,
    last: Mutex<u64>,
}

/// The place of one use in the order. Others come after it, so it must not be
/// kept for longer than handing the use over takes.
#[derive(Debug)]
pub struct Place<'a>(MutexGuard<'a, u64>);

impl Order {
    #[must_use]
    pub fn new(timeline: SharedSignal) -> Self {
        Self {
            timeline,
            last: Mutex::new(0),
        }
    }

    pub fn timeline(&self) -> &SharedSignal {
        &self.timeline
    }

    pub fn next(&self) -> Place<'_> {
        Place(self.last.lock())
    }
}

impl Place<'_> {
    /// The value to wait for.
    #[must_use]
    pub fn before(&self) -> u64 {
        *self.0
    }

    /// The value to signal.
    #[must_use]
    pub fn after(&self) -> u64 {
        *self.0 + 1
    }

    /// Notes that the use was handed over.
    pub fn take(mut self) {
        *self.0 += 1;
    }
}

/// A semaphore or a fence of Vulkan.
#[derive(Debug)]
pub struct SharedSignal(Descriptor);

impl Shareable for SharedSignal {
    const KIND: &'static str = "DxgkSharedSyncObject";
}

impl SharedSignal {
    #[must_use]
    pub fn new(file: OwnedFd) -> Self {
        Self(file.into())
    }

    /// A file of it for the driver to keep.
    ///
    /// # Errors
    ///
    /// Fails when the process that made it is gone with it, or there are too
    /// many files.
    pub fn file(&self) -> io::Result<OwnedFd> {
        self.0.as_fd().try_clone_to_owned()
    }
}

/// Lets programs use something one after the other: each waits for a key,
/// which the one before leaves behind.
#[derive(Debug)]
pub struct Turns {
    state: Mutex<Turn>,
    changed: Condvar,
}

#[derive(Debug)]
struct Turn {
    key: u64,
    is_taken: bool,
    fence: u64,
    data: Vec<u8>,
}

impl Shareable for Turns {
    const KIND: &'static str = "DxgkSharedKeyedMutexObject";
}

impl Turns {
    pub(crate) fn new(key: u64, data: Vec<u8>) -> Self {
        Self {
            state: Mutex::new(Turn {
                key,
                is_taken: false,
                fence: 0,
                data,
            }),
            changed: Condvar::new(),
        }
    }

    pub(crate) fn fence(&self) -> u64 {
        self.state.lock().fence
    }

    pub(crate) fn data(&self) -> Vec<u8> {
        self.state.lock().data.clone()
    }

    pub(crate) fn note(&self, fence: u64, data: Option<Vec<u8>>) {
        let _shared = Private::leave();
        let mut state = self.state.lock();
        state.fence = fence;
        if let Some(data) = data {
            state.data = data.clone();
        }
    }

    pub(crate) fn keep_first(&self, data: &[u8]) {
        let _shared = Private::leave();
        let mut state = self.state.lock();
        if state.data.is_empty() {
            state.data = data.to_vec();
        }
    }

    /// Waits for a key, forever without a time, and tells whether it came.
    pub fn take(&self, key: u64, patience: Option<Duration>) -> bool {
        let deadline = patience.map(|patience| Instant::now() + patience);
        let mut state = self.state.lock();
        while state.is_taken || state.key != key {
            state = match deadline {
                None => self.changed.wait(state),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return false;
                    }
                    self.changed.wait_timeout(state, left).0
                }
            };
        }
        state.is_taken = true;
        true
    }

    /// Leaves a key behind, unless nobody had taken one.
    pub fn leave(&self, key: u64) -> bool {
        let mut state = self.state.lock();
        if !state.is_taken {
            return false;
        }
        state.key = key;
        state.is_taken = false;
        drop(state);
        self.changed.notify_all();
        true
    }
}

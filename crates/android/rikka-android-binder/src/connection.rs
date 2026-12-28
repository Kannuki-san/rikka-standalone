use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::thread;

use rikka_sync::Mutex;

use crate::driver::{self, ContextTransaction, Transaction};
use crate::error::{Error, Result};
use crate::object::{Binder, Call, Caller, Local, Object, Stability};
use crate::reader::Reader;
use crate::remote::{Reference, Remote};
use crate::writer::Writer;

const BUFFER_LEN: usize = 4 << 20;
const MAX_THREADS: u32 = 31;
const ANSWERS_LEN: usize = 1024;
const THREAD_NAME: &str = "rikka-binder";
const UNKNOWN_TRANSACTION: i32 = -libc::EBADMSG;
const FAILED: i32 = i32::MIN;

type Reaction = Box<dyn FnOnce() + Send>;

/// This process's end of the binder driver.
#[derive(Clone, Debug)]
pub struct Connection(Arc<Shared>);

pub(crate) struct Shared {
    device: File,
    buffer: usize,
    remotes: Mutex<HashMap<u32, Weak<Reference>>>,
    watches: Mutex<HashMap<u64, Watch>>,
    next_watch: AtomicU64,
    manager: OnceLock<Local>,
}

struct Watch {
    handle: u32,
    react: Reaction,
}

/// What a thread has to say to the driver, and what it heard.
struct Conversation {
    connection: Arc<Shared>,
    commands: Vec<u8>,
    answers: Box<[u8; ANSWERS_LEN]>,
    at: usize,
    end: usize,
}

thread_local! {
    static CONVERSATIONS: RefCell<Vec<Weak<Shared>>> = const { RefCell::new(Vec::new()) };
    static LEAVING: Leaving = const { Leaving };
}

struct Leaving;

impl Drop for Leaving {
    fn drop(&mut self) {
        let _ = CONVERSATIONS.try_with(|known| {
            for connection in known.borrow().iter().filter_map(Weak::upgrade) {
                driver::exit_thread(&connection.device);
            }
        });
    }
}

impl Connection {
    /// Opens a binder device, such as `/dev/binder`.
    pub fn open(device: &Path) -> Result<Self> {
        let device = File::options().read(true).write(true).open(device)?;
        if driver::version(&device)? != driver::PROTOCOL {
            return Err(io::Error::from(io::ErrorKind::Unsupported).into());
        }
        driver::set_max_threads(&device, MAX_THREADS)?;
        let buffer = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                BUFFER_LEN,
                libc::PROT_READ,
                libc::MAP_PRIVATE | libc::MAP_NORESERVE,
                device.as_raw_fd(),
                0,
            )
        };
        if buffer == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self(Arc::new(Shared {
            device,
            buffer: buffer as usize,
            remotes: Mutex::default(),
            watches: Mutex::default(),
            next_watch: AtomicU64::new(1),
            manager: OnceLock::new(),
        })))
    }

    /// Makes `manager` the object everybody can call from the start, through
    /// which all others are found.
    pub fn manage(&self, manager: impl Object) -> Result<()> {
        if self.0.manager.set(Local::new(manager)).is_err() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
        }
        Ok(driver::set_context_manager(&self.0.device)?)
    }

    /// The object through which all others are found.
    pub fn manager(&self) -> Result<Binder> {
        let remote = self.0.remote(0, Stability::System)?;
        Ok(Binder::Remote(remote))
    }

    /// Answers calls on threads of its own from now on.
    pub fn serve(&self) -> Result<()> {
        Ok(spawn(Arc::clone(&self.0), driver::BC_ENTER_LOOPER)?)
    }
}

fn spawn(connection: Arc<Shared>, first: u32) -> io::Result<()> {
    let run = move || {
        let mut conversation = Conversation::new(connection);
        conversation.command(first);
        if let Err(error) = conversation.answer_forever() {
            tracing::error!(%error, "binder thread ended");
        }
    };
    let builder = thread::Builder::new().name(THREAD_NAME.to_owned());
    builder.spawn(run).map(|_| ())
}

impl Shared {
    pub(crate) fn remote(self: &Arc<Self>, handle: u32, stability: Stability) -> Result<Remote> {
        let mut remotes = self.remotes.lock();
        if let Some(known) = remotes.get(&handle).and_then(Weak::upgrade) {
            return Ok(Remote(known));
        }
        self.tell(driver::BC_ACQUIRE, &handle.to_le_bytes())?;
        let reference = Arc::new(Reference {
            connection: Arc::clone(self),
            handle,
            stability,
        });
        remotes.insert(handle, Arc::downgrade(&reference));
        Ok(Remote(reference))
    }

    pub(crate) fn forget(&self, reference: &Reference) {
        let handle = reference.handle;
        let watches: Vec<u64> = {
            let mut remotes = self.remotes.lock();
            let is_last = remotes
                .get(&handle)
                .is_some_and(|known| std::ptr::eq(known.as_ptr(), reference));
            if is_last {
                remotes.remove(&handle);
            }
            match is_last {
                true => self.watches_of(handle),
                false => Vec::new(),
            }
        };
        for cookie in watches {
            let _ = self.tell(driver::BC_CLEAR_DEATH, &death(handle, cookie));
        }
        let _ = self.tell(driver::BC_RELEASE, &handle.to_le_bytes());
    }

    fn watches_of(&self, handle: u32) -> Vec<u64> {
        let watches = self.watches.lock();
        let of_handle = watches.iter().filter(|(_, watch)| watch.handle == handle);
        of_handle.map(|(cookie, _)| *cookie).collect()
    }

    pub(crate) fn watch(&self, handle: u32, react: Reaction) -> Result<()> {
        let mut watches = self.watches.lock();
        if let Some(watch) = watches.values_mut().find(|watch| watch.handle == handle) {
            let before = std::mem::replace(&mut watch.react, Box::new(|| ()));
            watch.react = Box::new(move || {
                before();
                react();
            });
            return Ok(());
        }
        let cookie = self.next_watch.fetch_add(1, Ordering::Relaxed);
        watches.insert(cookie, Watch { handle, react });
        drop(watches);
        self.tell(driver::BC_REQUEST_DEATH, &death(handle, cookie))
    }

    pub(crate) fn free(&self, buffer: u64) {
        if let Err(error) = self.tell(driver::BC_FREE_BUFFER, &buffer.to_le_bytes()) {
            tracing::error!(%error, "failed to return binder buffer");
        }
    }

    fn tell(&self, command: u32, payload: &[u8]) -> Result<()> {
        let mut commands = command.to_le_bytes().to_vec();
        commands.extend(payload);
        driver::exchange(&self.device, &mut commands, &mut [])?;
        Ok(())
    }

    pub(crate) fn transact(
        self: &Arc<Self>,
        handle: u32,
        code: u32,
        data: Writer,
        flags: u32,
    ) -> Result<Option<Reader>> {
        let mut conversation = Conversation::new(Arc::clone(self));
        let transaction = Transaction {
            target: handle.into(),
            code,
            flags: flags | driver::TF_ACCEPT_FDS,
            ..outgoing(&data)
        };
        conversation.send(driver::BC_TRANSACTION, &transaction);
        conversation.wait(flags & driver::TF_ONE_WAY != 0)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.buffer as *mut _, BUFFER_LEN) };
    }
}

impl fmt::Debug for Shared {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Shared")
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

fn death(handle: u32, cookie: u64) -> Vec<u8> {
    let mut payload = handle.to_le_bytes().to_vec();
    payload.extend(cookie.to_le_bytes());
    payload
}

fn outgoing(parcel: &Writer) -> Transaction {
    Transaction {
        data_len: parcel.data.len() as u64,
        offsets_len: size_of_val(parcel.objects.as_slice()) as u64,
        data: parcel.data.as_ptr() as u64,
        offsets: parcel.objects.as_ptr() as u64,
        ..Transaction::default()
    }
}

impl Conversation {
    fn new(connection: Arc<Shared>) -> Self {
        LEAVING.with(|_| ());
        CONVERSATIONS.with_borrow_mut(|known| {
            let connection = Arc::downgrade(&connection);
            if !known.iter().any(|one| one.ptr_eq(&connection)) {
                known.push(connection);
            }
        });
        Self {
            connection,
            commands: Vec::new(),
            answers: Box::new([0; ANSWERS_LEN]),
            at: 0,
            end: 0,
        }
    }

    fn command(&mut self, command: u32) {
        self.commands.extend(command.to_le_bytes());
    }

    fn send(&mut self, command: u32, transaction: &Transaction) {
        self.command(command);
        let start = (&raw const *transaction).cast::<u8>();
        let bytes = unsafe { std::slice::from_raw_parts(start, size_of::<Transaction>()) };
        self.commands.extend(bytes);
    }

    fn next<T: Copy>(&mut self) -> T {
        let bytes = &self.answers[self.at..self.end];
        assert!(bytes.len() >= size_of::<T>(), "binder answer is cut off");
        self.at += size_of::<T>();
        unsafe { bytes.as_ptr().cast::<T>().read_unaligned() }
    }

    fn listen(&mut self) -> Result<u32> {
        while self.at == self.end {
            let device = &self.connection.device;
            self.end = driver::exchange(device, &mut self.commands, &mut self.answers[..])?;
            self.at = 0;
        }
        Ok(self.next())
    }

    fn answer_forever(&mut self) -> Result<()> {
        loop {
            let answer = self.listen()?;
            self.react(answer)?;
        }
    }

    fn wait(&mut self, is_one_way: bool) -> Result<Option<Reader>> {
        loop {
            match self.listen()? {
                driver::BR_TRANSACTION_COMPLETE | driver::BR_ONEWAY_SPAM_SUSPECT if is_one_way => {
                    return Ok(None);
                }
                driver::BR_TRANSACTION_PENDING_FROZEN if is_one_way => return Ok(None),
                driver::BR_TRANSACTION_COMPLETE => {}
                driver::BR_DEAD_REPLY => return Err(Error::Dead),
                driver::BR_FAILED_REPLY | driver::BR_FROZEN_REPLY => {
                    return Err(Error::Status(FAILED));
                }
                driver::BR_REPLY => {
                    let transaction: Transaction = self.next();
                    let mut reply = self.incoming(&transaction);
                    if transaction.flags & driver::TF_STATUS_CODE != 0 {
                        return Err(Error::Status(reply.i32()?));
                    }
                    return Ok(Some(reply));
                }
                answer => self.react(answer)?,
            }
        }
    }

    fn incoming(&self, transaction: &Transaction) -> Reader {
        let data = unsafe {
            std::slice::from_raw_parts(transaction.data as *const u8, transaction.data_len as usize)
        };
        let count = transaction.offsets_len as usize / size_of::<u64>();
        let objects = match count {
            0 => &[],
            _ => unsafe { std::slice::from_raw_parts(transaction.offsets as *const u64, count) },
        };
        unsafe { Reader::received(Arc::clone(&self.connection), data, objects) }
    }

    fn react(&mut self, answer: u32) -> Result<()> {
        match answer {
            driver::BR_NOOP
            | driver::BR_OK
            | driver::BR_TRANSACTION_COMPLETE
            | driver::BR_ONEWAY_SPAM_SUSPECT
            | driver::BR_TRANSACTION_PENDING_FROZEN
            | driver::BR_DEAD_REPLY
            | driver::BR_FAILED_REPLY => {}
            driver::BR_ERROR => {
                let code: i32 = self.next();
                return Err(io::Error::from_raw_os_error(-code).into());
            }
            driver::BR_SPAWN_LOOPER => {
                spawn(Arc::clone(&self.connection), driver::BC_REGISTER_LOOPER)?;
            }
            driver::BR_INCREFS => {
                let object: [u64; 2] = self.next();
                self.acknowledge(driver::BC_INCREFS_DONE, object);
            }
            driver::BR_ACQUIRE => {
                let object: [u64; 2] = self.next();
                unsafe { Local::acquire(object[1]) };
                self.acknowledge(driver::BC_ACQUIRE_DONE, object);
            }
            driver::BR_RELEASE => {
                let object: [u64; 2] = self.next();
                unsafe { Local::release(object[1]) };
            }
            driver::BR_DECREFS => {
                let _object: [u64; 2] = self.next();
            }
            driver::BR_TRANSACTION => {
                let transaction = self.next();
                self.serve(&transaction);
            }
            driver::BR_TRANSACTION_CONTEXT => {
                let transaction: ContextTransaction = self.next();
                self.serve(&transaction.transaction);
            }
            driver::BR_DEAD_BINDER => {
                let cookie: u64 = self.next();
                let watch = self.connection.watches.lock().remove(&cookie);
                self.command(driver::BC_DEAD_DONE);
                self.commands.extend(cookie.to_le_bytes());
                if let Some(watch) = watch {
                    (watch.react)();
                }
            }
            driver::BR_CLEAR_DEATH_DONE => {
                let cookie: u64 = self.next();
                self.connection.watches.lock().remove(&cookie);
            }
            unknown => {
                tracing::error!("unknown binder answer {unknown:#x}");
                return Err(io::Error::from(io::ErrorKind::InvalidData).into());
            }
        }
        Ok(())
    }

    fn acknowledge(&mut self, command: u32, object: [u64; 2]) {
        self.command(command);
        self.commands
            .extend(object.into_iter().flat_map(u64::to_le_bytes));
    }

    fn serve(&mut self, transaction: &Transaction) {
        let is_one_way = transaction.flags & driver::TF_ONE_WAY != 0;
        let object = match transaction.target {
            0 => self.connection.manager.get().cloned(),
            _ => Some(unsafe { Local::from_address(transaction.cookie) }),
        };
        let call = Call {
            code: transaction.code,
            caller: Caller {
                process: transaction.sender_process,
                user: transaction.sender_user,
            },
            is_one_way,
            data: self.incoming(transaction),
        };
        let answer = match object {
            Some(object) => object.answer(call),
            None => Err(Error::Dead),
        };
        if is_one_way {
            if let Err(error) = answer {
                tracing::debug!(%error, code = transaction.code, "one-way call failed");
            }
            return;
        }
        let (reply, flags) = match answer {
            Ok(reply) => (reply, 0),
            Err(Error::UnknownTransaction(_)) => {
                let mut status = Writer::new();
                status.i32(UNKNOWN_TRANSACTION);
                (status, driver::TF_STATUS_CODE)
            }
            Err(error) => {
                tracing::debug!(%error, code = transaction.code, "call failed");
                let mut status = Writer::new();
                status.status(Some(&error));
                (status, 0)
            }
        };
        let message = Transaction {
            flags,
            ..outgoing(&reply)
        };
        self.send(driver::BC_REPLY, &message);
        self.finish(reply);
    }

    /// Keeps a reply until the driver has taken it, and holds the objects in it.
    fn finish(&mut self, reply: Writer) {
        loop {
            let answer = match self.listen() {
                Ok(
                    driver::BR_TRANSACTION_COMPLETE
                    | driver::BR_DEAD_REPLY
                    | driver::BR_FAILED_REPLY
                    | driver::BR_FROZEN_REPLY,
                ) => break,
                Ok(answer) => self.react(answer),
                Err(error) => Err(error),
            };
            if let Err(error) = answer {
                tracing::error!(%error, "failed to send binder reply");
                break;
            }
        }
        drop(reply);
    }
}

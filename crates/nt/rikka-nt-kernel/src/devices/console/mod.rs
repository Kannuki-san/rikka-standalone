mod host;
mod queue;

use std::any::Any;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rikka_nt_abi::layout::{parameters, peb};
use rikka_nt_abi::{Handle, NtStatus};
use rikka_nt_shared::OnceLock;

use super::{Control, Device, Opening};
use crate::cpu::{User, copy_in};
use crate::files::File;
use crate::io::{Progress, Request};
use crate::objects::{Event, Object};
use crate::process::Process;
use crate::session::Session;
use crate::thread::current_thread_id;
use queue::{Asker, Function, Message, Piece, Queue, Reply};

pub(crate) use host::Terminal;

const FILE_DEVICE_CONSOLE: u32 = 0x50;
const IMPOSSIBLE_RIGHTS: u32 = 0xffed_fe40;

mod code {
    pub(super) const READ_MESSAGE: u32 = 0x50_0006;
    pub(super) const COMPLETE_MESSAGE: u32 = 0x50_000b;
    pub(super) const READ_INPUT: u32 = 0x50_000f;
    pub(super) const WRITE_OUTPUT: u32 = 0x50_0013;
    pub(super) const CALL: u32 = 0x50_0016;
    pub(super) const DISCONNECT: u32 = 0x50_001b;
    pub(super) const SET_SERVER: u32 = 0x50_001f;
    pub(super) const GET_SERVER_PROCESS: u32 = 0x50_0023;
    pub(super) const ALLOW_UI_ACCESS: u32 = 0x50_0033;
    pub(super) const LAUNCH_HOST: u32 = 0x50_0037;
}

#[derive(Debug)]
struct Host {
    process: u32,
    has_input: Arc<Object>,
}

#[derive(Debug, Default)]
struct Console {
    queue: Queue,
    host: OnceLock<Host>,
    servers: AtomicU32,
    links: AtomicU32,
}

#[derive(Debug)]
struct Link(Arc<Console>);

impl Link {
    fn new(console: &Arc<Console>) -> Self {
        console.links.fetch_add(1, Ordering::AcqRel);
        Self(console.clone())
    }
}

impl Deref for Link {
    type Target = Arc<Console>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if self.0.links.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.queue.close();
        }
    }
}

#[derive(Debug)]
struct Server(Arc<Console>);

#[derive(Debug)]
struct Reference(Link);

#[derive(Debug)]
pub(crate) struct Connection {
    console: Link,
    owner: u32,
    process: u64,
    input: u64,
    output: u64,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Input,
    Output,
    Made(u64),
}

#[derive(Debug)]
struct Client {
    console: Option<Link>,
    kind: Kind,
    has_input: Arc<Object>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum Wanted {
    CurrentInput = 1,
    CurrentOutput = 2,
    NewOutput = 3,
    Generic = 4,
}

pub(super) fn open(name: &str, opening: &Opening) -> Result<Arc<dyn Device>, NtStatus> {
    match name {
        "server" => Ok(Server::open(Arc::default())),
        "connect" => {
            let process = opening
                .attribute("attach")
                .and_then(<[u8]>::first_chunk)
                .map(|id| u64::from_le_bytes(*id) as u32)
                .ok_or(NtStatus::INVALID_HANDLE)?;
            let process = Session::current()
                .process(process)
                .ok_or(NtStatus::INVALID_CID)?;
            let console = with_connection(&process, |connection| Arc::clone(&connection.console))?;
            Connection::open(&console, opening)
        }
        "input" | "output" => {
            let current = Process::current_shared();
            let console = with_connection(&current, |connection| Arc::clone(&connection.console))?;
            Client::of_user(name, None, &console, opening)
        }
        name => {
            let current = Process::current_shared();
            let (console, process) = with_connection(&current, |connection| {
                (Arc::clone(&connection.console), connection.process)
            })?;
            Client::make(name, &console, process, opening)
        }
    }
}

fn with_connection<T>(
    process: &Arc<Process>,
    using: impl FnOnce(&Connection) -> T,
) -> Result<T, NtStatus> {
    let object = process.handles.get(console_handle(process)?);
    let object = object.map_err(|_| NtStatus::INVALID_HANDLE)?;
    let found = object
        .expect::<File>()
        .ok()
        .and_then(File::device)
        .and_then(|device| (&**device as &dyn Any).downcast_ref::<Connection>())
        .filter(|connection| connection.owner == process.id());
    found.map(using).ok_or(NtStatus::UNSUCCESSFUL)
}

fn console_handle(process: &Process) -> Result<Handle, NtStatus> {
    let read = |at: u64, len: usize| -> Result<u64, NtStatus> {
        let mut bytes = [0; 8];
        if process.is_current() {
            copy_in(at, &mut bytes[..len])?;
        } else {
            crate::services::copy_from(process, at, &mut bytes[..len])?;
        }
        Ok(u64::from_le_bytes(bytes))
    };
    match &process.narrow {
        Some(narrow) => narrow.console(|at| read(at, 4)).map(Handle),
        None => {
            let block = read(process.peb + peb::PROCESS_PARAMETERS as u64, 8)?;
            read(block + parameters::CONSOLE_HANDLE as u64, 8).map(Handle)
        }
    }
}

impl Console {
    fn host(&self) -> Result<&Host, NtStatus> {
        const NO_HOST: NtStatus = NtStatus(0xc000_0184);
        self.host.get().ok_or(NO_HOST)
    }

    fn ask(&self, message: Message, reply: &Reply) -> Result<queue::Answer, NtStatus> {
        self.queue.send(message)?;
        reply.wait()
    }
}

impl Server {
    fn open(console: Arc<Console>) -> Arc<dyn Device> {
        console.servers.fetch_add(1, Ordering::AcqRel);
        Arc::new(Self(console))
    }

    fn set_host(&self, input: &[u8]) -> Result<Progress, NtStatus> {
        const ALREADY_SET: NtStatus = NtStatus(0xc000_0184);
        let event = input
            .try_into()
            .map_err(|_| NtStatus::INVALID_BUFFER_SIZE)?;
        let process = Process::current();
        let has_input = process.handles.get(Handle(u64::from_le_bytes(event)))?;
        has_input.expect::<Event>()?;
        let host = Host {
            process: process.id(),
            has_input,
        };
        self.0.host.set(host).map_err(|_| ALREADY_SET)?;
        Ok(Progress::done(Vec::new()))
    }
}

impl Device for Server {
    fn kind(&self) -> u32 {
        FILE_DEVICE_CONSOLE
    }

    fn control(&self, call: Control, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        let queue = &self.0.queue;
        let done = |done: Result<(), NtStatus>| done.map(|()| Progress::done(Vec::new()));
        match call.code {
            code::READ_MESSAGE => {
                if !call.input.is_empty()
                    && let Err(status) = queue.complete(&call.input)
                {
                    tracing::debug!(%status, "answer to nobody");
                }
                queue.next(request)
            }
            code::COMPLETE_MESSAGE => done(queue.complete(&call.input)),
            code::READ_INPUT => done(queue.read_input(&call.input)),
            code::WRITE_OUTPUT => done(queue.write_output(&call.input)),
            code::DISCONNECT => {
                queue.close();
                Ok(Progress::done(Vec::new()))
            }
            code::SET_SERVER => self.set_host(&call.input),
            code::ALLOW_UI_ACCESS => Ok(Progress::done(Vec::new())),
            code::LAUNCH_HOST => host::launch(&self.0, User::new(call.raw_input)),
            _ => Err(NtStatus::INVALID_DEVICE_REQUEST),
        }
    }

    fn open(&self, name: &str, opening: &Opening) -> Result<Arc<dyn Device>, NtStatus> {
        match name {
            "reference" => Ok(Arc::new(Reference(Link::new(&self.0)))),
            "input" | "output" => Client::of_user(name, Some(Link::new(&self.0)), &self.0, opening),
            _ => Err(NtStatus::OBJECT_NAME_NOT_FOUND),
        }
    }

    fn close(&self) {
        if self.0.servers.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.queue.close();
        }
    }
}

impl Device for Reference {
    fn kind(&self) -> u32 {
        FILE_DEVICE_CONSOLE
    }

    fn open(&self, name: &str, opening: &Opening) -> Result<Arc<dyn Device>, NtStatus> {
        match name {
            "connect" => Connection::open(&self.0, opening),
            _ => Err(NtStatus::OBJECT_NAME_NOT_FOUND),
        }
    }
}

impl Connection {
    fn open(console: &Arc<Console>, opening: &Opening) -> Result<Arc<dyn Device>, NtStatus> {
        const ANSWER_LEN: usize = 0x18;
        let owner = Process::current().id();
        let reply = Arc::new(Reply::default());
        let message = Message {
            function: Function::Connect,
            process: owner.into(),
            object: current_thread_id().into(),
            input: opening.attribute("server").unwrap_or_default().to_vec(),
            output: Vec::new(),
            output_len: ANSWER_LEN,
            asker: Asker::Opening(reply.clone()),
        };
        let answer = console.ask(message, &reply)?;
        let (words, _) = answer.bytes.as_chunks::<8>();
        let mut words = words.iter().map(|word| u64::from_le_bytes(*word));
        let mut next = || words.next().unwrap_or_default();
        Ok(Arc::new(Self {
            console: Link::new(console),
            owner,
            process: next(),
            input: next(),
            output: next(),
        }))
    }
}

impl Device for Connection {
    fn kind(&self) -> u32 {
        FILE_DEVICE_CONSOLE
    }

    fn control(&self, call: Control, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        match call.code {
            code::CALL => {
                let call = Call::read(&call.input)?;
                let object = match call.client {
                    client if client.is_null() => 0,
                    client => {
                        let object = Process::current().handles.get(client)?;
                        let device = object.expect::<File>()?.device();
                        device
                            .and_then(|device| (&**device as &dyn Any).downcast_ref::<Client>())
                            .ok_or(NtStatus::INVALID_HANDLE)?
                            .object_for(self)?
                    }
                };
                call.send(self, object, request)
            }
            code::GET_SERVER_PROCESS => {
                let process = self.console.host()?.process;
                Ok(Progress::done(u64::from(process).to_le_bytes().to_vec()))
            }
            _ => Err(NtStatus::INVALID_DEVICE_REQUEST),
        }
    }

    fn open(&self, name: &str, opening: &Opening) -> Result<Arc<dyn Device>, NtStatus> {
        match name {
            "reference" => Ok(Arc::new(Reference(Link::new(&self.console)))),
            "input" | "output" => Client::of_user(name, None, &self.console, opening),
            name => Client::make(name, &self.console, self.process, opening),
        }
    }

    fn close(&self) {
        let _ = self.console.queue.send(Message {
            function: Function::Disconnect,
            process: self.process,
            object: 0,
            input: Vec::new(),
            output: Vec::new(),
            output_len: 0,
            asker: Asker::Nobody,
        });
    }
}

struct Call {
    client: Handle,
    input: Vec<u8>,
    output: Vec<Piece>,
}

impl Call {
    fn read(bytes: &[u8]) -> Result<Self, NtStatus> {
        let (words, _) = bytes.as_chunks::<8>();
        let word = |at: usize| {
            words
                .get(at)
                .map(|word| u64::from_le_bytes(*word))
                .ok_or(NtStatus::INVALID_BUFFER_SIZE)
        };
        let counts = word(1)?;
        let (inputs, outputs) = ((counts & 0xffff_ffff) as usize, (counts >> 32) as usize);
        let piece = |index: usize| {
            Ok::<_, NtStatus>(Piece {
                len: (word(2 + index * 2)? & 0xffff_ffff) as usize,
                at: word(3 + index * 2)?,
            })
        };
        let mut input = Vec::new();
        for index in 0..inputs {
            let piece = piece(index)?;
            let start = input.len();
            input.resize(start + piece.len, 0);
            copy_in(piece.at, &mut input[start..])?;
        }
        Ok(Self {
            client: Handle(word(0)?),
            input,
            output: (inputs..inputs + outputs)
                .map(piece)
                .collect::<Result<_, _>>()?,
        })
    }

    fn send(
        self,
        connection: &Connection,
        object: u64,
        request: &Arc<Request>,
    ) -> Result<Progress, NtStatus> {
        connection.console.queue.send(Message {
            function: Function::Call,
            process: connection.process,
            object,
            input: self.input,
            output_len: self.output.iter().map(|piece| piece.len).sum(),
            output: self.output,
            asker: Asker::Request(request.clone()),
        })?;
        Ok(Progress::Pending)
    }
}

impl Client {
    fn of_user(
        name: &str,
        own: Option<Link>,
        console: &Console,
        opening: &Opening,
    ) -> Result<Arc<dyn Device>, NtStatus> {
        if opening.access & IMPOSSIBLE_RIGHTS != 0 {
            return Err(NtStatus::ACCESS_DENIED);
        }
        let has_input = console.host()?.has_input.clone();
        Ok(Arc::new(Self {
            console: own,
            kind: if name == "input" {
                Kind::Input
            } else {
                Kind::Output
            },
            has_input,
        }))
    }

    fn make(
        name: &str,
        console: &Arc<Console>,
        process: u64,
        opening: &Opening,
    ) -> Result<Arc<dyn Device>, NtStatus> {
        const SHARES_ALL: u32 = 3;
        const RIGHTS: [(u32, u32); 3] = [
            (0x12_0089, 0x8000_0000),
            (0x12_0116, 0x4000_0000),
            (0x12_00a0, 0x2000_0000),
        ];
        let wanted = match name {
            "console" => Wanted::Generic,
            "currentin" => Wanted::CurrentInput,
            "currentout" => Wanted::CurrentOutput,
            "screenbuffer" => Wanted::NewOutput,
            _ => return Err(NtStatus::OBJECT_NAME_NOT_FOUND),
        };
        let has_input = console.host()?.has_input.clone();
        if opening.access & IMPOSSIBLE_RIGHTS != 0 {
            return Err(NtStatus::ACCESS_DENIED);
        }
        let access = RIGHTS
            .iter()
            .filter(|(specific, _)| opening.access & specific == *specific)
            .fold(0, |access, (_, generic)| access | generic);
        let sharing = match wanted {
            Wanted::NewOutput => opening.sharing,
            _ => SHARES_ALL,
        };
        let mut input = Vec::new();
        for half in [wanted as u32, sharing, access] {
            input.extend(half.to_le_bytes());
        }
        input.extend(opening.attribute("").unwrap_or_default());
        let reply = Arc::new(Reply::default());
        let message = Message {
            function: Function::CreateObject,
            process,
            object: 0,
            input,
            output: Vec::new(),
            output_len: 0,
            asker: Asker::Opening(reply.clone()),
        };
        let made = console.ask(message, &reply)?.information;
        Ok(Arc::new(Self {
            console: Some(Link::new(console)),
            kind: Kind::Made(made),
            has_input,
        }))
    }

    fn object_for(&self, connection: &Connection) -> Result<u64, NtStatus> {
        if let Some(console) = &self.console
            && !Arc::ptr_eq(console, &connection.console)
        {
            return Err(NtStatus::INVALID_HANDLE);
        }
        Ok(match self.kind {
            Kind::Input => connection.input,
            Kind::Output => connection.output,
            Kind::Made(object) => object,
        })
    }

    fn send(
        &self,
        request: &Arc<Request>,
        message: impl FnOnce(&Connection, u64) -> Result<Message, NtStatus>,
    ) -> Result<Progress, NtStatus> {
        with_connection(request.process(), |connection| {
            let object = self.object_for(connection)?;
            let message = message(connection, object)?;
            connection.console.queue.send(message)?;
            Ok(Progress::Pending)
        })?
    }
}

impl Device for Client {
    fn kind(&self) -> u32 {
        FILE_DEVICE_CONSOLE
    }

    fn signal(&self) -> Option<&Arc<Object>> {
        Some(&self.has_input)
    }

    fn control(&self, call: Control, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        if call.code != code::CALL {
            return Err(NtStatus::INVALID_DEVICE_REQUEST);
        }
        let call = Call::read(&call.input)?;
        with_connection(request.process(), |connection| {
            call.send(connection, self.object_for(connection)?, request)
        })?
    }

    fn read(&self, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        self.send(request, |connection, object| {
            let output = Piece {
                at: request.buffer(),
                len: request.capacity(),
            };
            Ok(Message {
                function: Function::Read,
                process: connection.process,
                object,
                input: Vec::new(),
                output_len: output.len,
                output: vec![output],
                asker: Asker::Request(request.clone()),
            })
        })
    }

    fn write(&self, bytes: Vec<u8>, request: &Arc<Request>) -> Result<Progress, NtStatus> {
        self.send(request, |connection, object| {
            Ok(Message {
                function: Function::Write,
                process: connection.process,
                object,
                input: bytes,
                output: Vec::new(),
                output_len: 0,
                asker: Asker::Request(request.clone()),
            })
        })
    }

    fn close(&self) {
        let (Some(console), Kind::Made(object)) = (&self.console, self.kind) else {
            return;
        };
        let _ = console.queue.send(Message {
            function: Function::CloseObject,
            process: 0,
            object,
            input: Vec::new(),
            output: Vec::new(),
            output_len: 0,
            asker: Asker::Nobody,
        });
    }
}

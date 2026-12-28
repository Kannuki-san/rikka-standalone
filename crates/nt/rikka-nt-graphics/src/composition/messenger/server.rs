use std::collections::HashMap;
use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_com::{Class, Guid, HResult, Interface, make};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{
    ObjectRef, Protect, User, allocate, call_function, driver_functions, windows_functions,
};
use rikka_nt_shared::Mutex;

use super::{OFFICE, Office, Order};

const NAME: &str = "System\\CompositionEngine";
const ACCESS: &str = "D:(A;;0x01;;;WD)(A;;0x01;;;AC)";

const HOST: Interface = Interface {
    id: Guid::new("6dfae6da-7941-4c1e-a565-c18161b30018"),
    extends: &[],
    methods: || {
        function_table! {
            OnItemMessage => refuse_message,
            OnPeerConnected => note_peer,
            OnPeerDisconnected => note_peer,
            OnItemFreed => note_peer,
            OnPeerRequestsConnect => note_peer,
        }
        .to_vec()
    },
};

#[derive(Debug)]
struct Host;

impl Class for Host {
    const INTERFACES: &'static [&'static Interface] = &[&HOST];
}

fn refuse_message(_this: u64, _peer: u32, _item: u32, _data: u64, _message: u64, _len: u32) -> u32 {
    HResult::NOT_IMPLEMENTED.0
}

fn note_peer(_this: u64, _peer: u32, _item: u32, _data: u64, _more: u64) -> u32 {
    HResult::OK.0
}

#[derive(Clone, Copy, Debug)]
struct Object(u64);

impl Object {
    fn call(self, method: usize, arguments: &[u64]) -> Result<(), NtStatus> {
        let table = User::<u64>::new(self.0).read()?;
        let function = User::<u64>::new(table + (method * size_of::<u64>()) as u64).read()?;
        let arguments: Vec<u64> = std::iter::once(self.0)
            .chain(arguments.iter().copied())
            .collect();
        checked(call_function(function, &arguments)?)
    }
}

fn checked(answer: u64) -> Result<(), NtStatus> {
    let result = HResult(answer as u32);
    if result.is_failure() {
        tracing::debug!(result = result.0, "call for messages failed");
        return Err(NtStatus::UNSUCCESSFUL);
    }
    Ok(())
}

#[derive(Debug)]
struct Desk {
    start: u64,
}

impl Desk {
    const LEN: usize = 0x1_0000;
    const INPUT_AT: u64 = 0x100;

    fn new() -> Result<Self, NtStatus> {
        let room = allocate(Self::LEN, Protect::READ_WRITE)?;
        Ok(Self {
            start: room.start as u64,
        })
    }

    fn answer(&self, index: u64) -> User<u64> {
        User::new(self.start + index * size_of::<u64>() as u64)
    }

    fn input(&self, bytes: &[u8]) -> Result<u64, NtStatus> {
        let at = self.start + Self::INPUT_AT;
        User::new(at).write_all(bytes)?;
        Ok(at)
    }

    fn text(&self, text: &str) -> Result<u64, NtStatus> {
        let units = text.encode_utf16().chain([0]);
        self.input(&units.flat_map(u16::to_le_bytes).collect::<Vec<_>>())
    }
}

#[derive(Debug)]
struct Conversation {
    desk: Desk,
    session: Object,
    items: Object,
    server: Object,
    peers: HashMap<u64, u32>,
}

impl Conversation {
    fn open() -> Result<Self, NtStatus> {
        const CREATE_PORT: usize = 8;
        const JOIN_AS_SERVER: usize = 38;
        const SDDL_REVISION: u64 = 1;
        const SERVER: Guid = Guid::new("5e648581-8bf0-4f2a-9f51-28d09a2202d6");
        let desk = Desk::new()?;
        let [create] = windows_functions("CoreMessaging.dll", ["CoreUICreateEx"])?;
        let [describe] = windows_functions(
            "advapi32.dll",
            ["ConvertStringSecurityDescriptorToSecurityDescriptorW"],
        )?;
        let answer = desk.answer(0);
        let object = || answer.read().map(Object);
        checked(call_function(create, &[1, answer.address()])?)?;
        let session = object()?;
        let access = desk.text(ACCESS)?;
        call_function(describe, &[access, SDDL_REVISION, answer.address(), 0])?;
        session.call(CREATE_PORT, &[answer.read()?, answer.address()])?;
        let port = answer.read()?;
        let scope = desk.answer(2);
        scope.write(0)?;
        desk.answer(3).write(1)?;
        let number = desk.answer(4);
        let host = make(Arc::new(Host))?;
        session.call(
            JOIN_AS_SERVER,
            &[
                desk.text(NAME)?,
                port,
                scope.address(),
                1,
                1,
                1,
                host,
                number.address(),
                answer.address(),
            ],
        )?;
        let items = object()?;
        let identifier = desk.answer(5);
        identifier.cast::<Guid>().write(SERVER)?;
        items.call(0, &[identifier.address(), answer.address()])?;
        Ok(Self {
            server: object()?,
            desk,
            session,
            items,
            peers: HashMap::new(),
        })
    }

    fn run(self, office: &Office) -> Result<(), NtStatus> {
        const REGISTER_WAIT: usize = 34;
        const RUN: usize = 29;
        const ALL_ACCESS: u32 = 0x1f_0003;
        let session = self.session;
        *CONVERSATION.lock() = Some(self);
        let arrived = ObjectRef::new_event(false);
        let handle = arrived.open(ALL_ACCESS);
        let functions = driver_functions(function_table! { OrdersArrived => orders_arrived, })?;
        if office.arrived.set(arrived.clone()).is_err() {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        arrived.set_event()?;
        session.call(REGISTER_WAIT, &[handle.0, functions[0], 0])?;
        session.call(RUN, &[])
    }

    fn fulfil(&mut self, order: Order) -> Result<(), NtStatus> {
        const ADMIT: usize = 4;
        const SEND: usize = 8;
        match order {
            Order::Admit {
                connection,
                process,
            } => {
                let peer = self.desk.answer(0);
                self.server
                    .call(ADMIT, &[connection, process.into(), peer.address()])?;
                let peer = peer.read()? as u32;
                tracing::debug!(connection, process, peer, "program hears of its visuals");
                self.peers.insert(connection, peer);
                Ok(())
            }
            Order::Send {
                connection,
                callback,
                message,
            } => {
                let peer = *self
                    .peers
                    .get(&connection)
                    .ok_or(NtStatus::INVALID_PARAMETER)?;
                let bytes = message.bytes();
                let at = self.desk.input(bytes)?;
                self.items.call(
                    SEND,
                    &[peer.into(), callback.into(), at, bytes.len() as u64],
                )
            }
        }
    }
}

static CONVERSATION: Mutex<Option<Conversation>> = Mutex::new(None);

fn orders_arrived(_data: u64, _status: u32, _event: u64) -> u32 {
    let taken = CONVERSATION.lock().take();
    if let (Some(mut conversation), Some(office)) = (taken, OFFICE.get()) {
        while let Some(order) = office.next() {
            tracing::trace!(?order, "message about visuals");
            if let Err(status) = conversation.fulfil(order) {
                tracing::warn!(%status, "failed to send message about visuals");
            }
        }
        *CONVERSATION.lock() = Some(conversation);
    }
    HResult::OK.0
}

pub(super) fn serve() -> u32 {
    let Some(office) = OFFICE.get() else {
        return 1;
    };
    match Conversation::open().and_then(|conversation| conversation.run(office)) {
        Ok(()) => 0,
        Err(status) => {
            tracing::error!(%status, "conversation about visuals ended");
            1
        }
    }
}

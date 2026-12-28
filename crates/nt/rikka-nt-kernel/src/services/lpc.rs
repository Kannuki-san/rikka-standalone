use std::sync::Arc;

use rikka_nt_abi::csr::{PortView, RemotePortView};
use rikka_nt_abi::{Handle, NtStatus, ObjectAttributes, UnicodeString};

use super::arguments::{DONE, Flag, Reply};
use super::memory::exchange;
use super::message::{Header, MessageAt, hand_over};
use super::port::{PORT_ACCESS, impersonate as impersonate_sender, listener, port_of, sender};
use super::sync::{create, deadline};
use super::token::read_sid;
use crate::cpu::User;
use crate::csr;
use crate::objects::{Deadline, Name, Object, read_text};
use crate::ports::{
    HEADER_LEN, Kind, Limits, Manner, Mapped, Message, Parcel, Port, Sent, SharedView, port_flag,
};
use crate::process::Process;
use crate::security::Token;
use crate::session::Session;

const AWAITED: Manner = Manner {
    releases: false,
    is_synchronous: true,
};
const FINAL: Manner = Manner {
    releases: true,
    is_synchronous: false,
};

fn parcel(message: MessageAt, header: &Header) -> Result<Parcel, NtStatus> {
    Ok(Parcel {
        data: message.read_data(header)?,
        data_offset: match header.data_offset {
            0 => 0,
            at => message.total_to_kernel(at.into()) as u16,
        },
        ..Parcel::default()
    })
}

fn answered(header: &Header) -> Result<Arc<Message>, NtStatus> {
    let message = Session::current().messages.get(header.id);
    message.ok_or(NtStatus::REPLY_MESSAGE_MISMATCH)
}

fn take_answer(sent: &Sent, to: MessageAt) -> Reply {
    let answer = sent.wait(Deadline::Never)?;
    hand_over(&answer, to, User::new(0), User::new(0))?;
    DONE
}

fn make_port(
    handle: User<Handle>,
    attributes: User<ObjectAttributes>,
    message_len: u32,
    flags: u32,
) -> Reply {
    const LARGEST: u32 = 0xffff;
    if message_len > LARGEST {
        return Err(NtStatus::INVALID_PARAMETER_4);
    }
    let limits = Limits {
        flags: port_flag::IS_CLASSIC | flags,
        message_len: if message_len == 0 {
            LARGEST
        } else {
            message_len
        } as usize,
    };
    create(handle, PORT_ACCESS, attributes, |_| {
        Ok(Object::Port(Port::listen(limits)))
    })
}

pub(super) fn create_port(
    handle: User<Handle>,
    attributes: User<ObjectAttributes>,
    _information_len: u32,
    message_len: u32,
    _pool_len: u32,
) -> Reply {
    make_port(handle, attributes, message_len, 0)
}

pub(super) fn create_waitable_port(
    handle: User<Handle>,
    attributes: User<ObjectAttributes>,
    _information_len: u32,
    message_len: u32,
    _pool_len: u32,
) -> Reply {
    make_port(handle, attributes, message_len, port_flag::IS_WAITED_FOR)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn connect(
    handle: User<Handle>,
    name: User<UnicodeString>,
    quality: u64,
    client_view: User<PortView>,
    server_view: User<RemotePortView>,
    message_limit: User<u32>,
    information: User<u8>,
    information_len: User<u32>,
) -> Reply {
    connect_to_owner(
        handle,
        name,
        quality,
        client_view,
        User::new(0),
        server_view,
        message_limit,
        information,
        information_len,
    )
}

fn write_remote(at: User<RemotePortView>, view: Mapped) -> Result<(), NtStatus> {
    let Some(at) = at.given() else {
        return Ok(());
    };
    at.write(RemotePortView {
        length: size_of::<RemotePortView>() as u32,
        padding: 0,
        view_size: view.len,
        view_base: view.base,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn connect_to_owner(
    handle: User<Handle>,
    name: User<UnicodeString>,
    _quality: u64,
    client_view: User<PortView>,
    owner: User<u8>,
    server_view: User<RemotePortView>,
    message_limit: User<u32>,
    information: User<u8>,
    information_len: User<u32>,
) -> Reply {
    let name = read_text(name)?;
    let process = Process::current();
    let subsystem = format!("{}\\ApiPort", csr::directory(process.session()));
    if name.eq_ignore_ascii_case(&subsystem) {
        csr::connect(client_view, server_view, message_limit, information.cast())?;
        let port = Arc::new(Object::SubsystemPort);
        handle.write(process.handles.insert(port, PORT_ACCESS, false))?;
        return DONE;
    }
    let object = listener(&Name::absolute(name))?;
    let listener = object.expect_port()?;
    if let Some(owner) = owner.given() {
        let (_, token) = listener.maker();
        if read_sid(owner.address())? != token.expect::<Token>()?.user() {
            return Err(NtStatus::SERVER_SID_MISMATCH);
        }
    }
    let room = match information_len.given().filter(|_| !information.is_null()) {
        Some(len) => len.read()? as usize,
        None => 0,
    };
    let limits = Limits {
        flags: port_flag::IS_CLASSIC,
        message_len: listener.message_len(),
    };
    let given = room.min(limits.message_len.saturating_sub(HEADER_LEN));
    let parcel = Parcel {
        data: information.read_all(given)?,
        ..Parcel::default()
    };
    let offered = client_view.given().map(User::read).transpose()?;
    let port = Port::client_of(listener, limits);
    let own_view = match &offered {
        Some(view) => port.offer_view(SharedView::new(
            Handle(view.section),
            view.section_offset.into(),
            view.view_size,
        )?)?,
        None => Mapped::default(),
    };
    let answer = port.ask(sender()?, parcel, true).wait(Deadline::Never);
    let answer = answer.inspect_err(|_| port.unmap_views())?;
    let [taken, returned] = port.exchanged_views();
    if let Some(view) = offered {
        client_view.write(PortView {
            view_size: own_view.len,
            view_base: own_view.base,
            remote_base: taken.base,
            ..view
        })?;
    }
    write_remote(server_view, returned)?;
    if let Some(limit) = message_limit.given() {
        limit.write(listener.message_len() as u32)?;
    }
    if room != 0 {
        let data = answer.message.data();
        let told = &data[..data.len().min(room)];
        information.write_all(told)?;
        information_len.write(told.len() as u32)?;
    }
    let object = Arc::new(Object::Port(port));
    handle.write(process.handles.insert(object, PORT_ACCESS, false))?;
    DONE
}

pub(super) fn listen(port: Handle, request: User<u8>) -> Reply {
    let port = port_of(port)?;
    loop {
        if receive(&port, User::new(0), request, Deadline::Never)? == Some(Kind::ConnectionRequest)
        {
            return DONE;
        }
    }
}

fn receive(
    port: &Arc<Port>,
    context: User<u64>,
    to: User<u8>,
    deadline: Deadline,
) -> Result<Option<Kind>, NtStatus> {
    let received = port.receive(usize::MAX, deadline);
    let Some(delivery) = received.map_err(|_| NtStatus::PORT_MESSAGE_TOO_LONG)? else {
        return Ok(None);
    };
    hand_over(
        &delivery,
        MessageAt::classic(to),
        User::new(0),
        User::new(0),
    )?;
    if let Some(context) = context.given() {
        context.write(delivery.port.context())?;
    }
    Ok(Some(delivery.kind))
}

pub(super) fn accept(
    handle: User<Handle>,
    context: u64,
    answer: User<u8>,
    Flag(does_accept): Flag,
    server_view: User<PortView>,
    client_view: User<RemotePortView>,
) -> Reply {
    let answer = MessageAt::known(answer)?;
    let header = answer.read()?;
    let request = answered(&header)?;
    if !does_accept {
        Port::refuse(&request);
        return DONE;
    }
    let parcel = parcel(answer, &header)?;
    let listener = request.answerer();
    let limits = Limits {
        flags: port_flag::IS_CLASSIC,
        message_len: listener.message_len(),
    };
    let port = listener.make_server(&request, limits, context)?;
    let client = request.origin().clone();
    port.confirm_later(request, parcel);
    let shared = share_views(&port, &client, server_view, client_view);
    shared.inspect_err(|_| port.abandon_handshake())?;
    let object = Arc::new(Object::Port(port.clone()));
    let made = Process::current()
        .handles
        .insert(object, PORT_ACCESS, false);
    if context == 0 {
        port.set_context(made.0);
    }
    handle.write(made)?;
    DONE
}

fn share_views(
    port: &Port,
    client: &Port,
    server_view: User<PortView>,
    client_view: User<RemotePortView>,
) -> Result<(), NtStatus> {
    write_remote(client_view, port.take_offered(client)?)?;
    let Some(server_view) = server_view.given() else {
        return Ok(());
    };
    let view = server_view.read()?;
    let shared = SharedView::new(
        Handle(view.section),
        view.section_offset.into(),
        view.view_size,
    )?;
    let [own, remote] = port.return_view(client, shared)?;
    server_view.write(PortView {
        view_size: own.len,
        view_base: own.base,
        remote_base: remote.base,
        ..view
    })
}

pub(super) fn complete_connection(port: Handle) -> Reply {
    port_of(port)?.confirm_now()?;
    DONE
}

pub(super) fn request(port: Handle, request: User<u8>) -> Reply {
    let request = MessageAt::classic(request);
    let parcel = parcel(request, &request.read()?)?;
    port_of(port)?.send(sender()?, FINAL, parcel)?;
    DONE
}

pub(super) fn request_and_wait(port: Handle, request: User<u8>, answer: User<u8>) -> Reply {
    let object = Process::current().handles.get(port)?;
    if matches!(&*object, Object::SubsystemPort) {
        if request.address() != answer.address() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        csr::call(request.cast())?;
        return DONE;
    }
    let port = object.expect_port()?;
    let request = MessageAt::widened(request);
    let header = request.read()?;
    let parcel = parcel(request, &header)?;
    let sent = if header.is_request() {
        port.pass(&answered(&header)?, AWAITED, Kind::Request, parcel)?
    } else {
        port.send(sender()?, AWAITED, parcel)?
    };
    take_answer(&sent, MessageAt::widened(answer))
}

fn send_reply(port: &Arc<Port>, reply: User<u8>, manner: Manner) -> Result<Sent, NtStatus> {
    let reply = MessageAt::classic(reply);
    let header = reply.read()?;
    port.pass(
        &answered(&header)?,
        manner,
        Kind::Reply,
        parcel(reply, &header)?,
    )
}

pub(super) fn reply(port: Handle, reply: User<u8>) -> Reply {
    send_reply(&port_of(port)?, reply, FINAL)?;
    DONE
}

pub(super) fn reply_and_wait(port: Handle, reply: User<u8>) -> Reply {
    let sent = send_reply(&port_of(port)?, reply, AWAITED)?;
    take_answer(&sent, MessageAt::classic(reply))
}

pub(super) fn reply_and_receive(
    port: Handle,
    context: User<u64>,
    reply: User<u8>,
    received: User<u8>,
) -> Reply {
    reply_and_receive_until(port, context, reply, received, User::new(0))
}

pub(super) fn reply_and_receive_until(
    port: Handle,
    context: User<u64>,
    reply: User<u8>,
    received: User<u8>,
    timeout: User<i64>,
) -> Reply {
    let deadline = deadline(timeout)?;
    let port = port_of(port)?;
    if !reply.is_null() {
        send_reply(&port, reply, FINAL)?;
    }
    match receive(&port, context, received, deadline)? {
        Some(_) => DONE,
        None => Ok(NtStatus::TIMEOUT),
    }
}

pub(super) fn impersonate(port: Handle, message: User<u8>) -> Reply {
    impersonate_sender(port, message, 0)
}

pub(super) fn query(
    port: Handle,
    _class: u32,
    _to: User<u8>,
    _len: u32,
    _returned: User<u32>,
) -> Reply {
    port_of(port)?;
    Err(NtStatus::INVALID_INFO_CLASS)
}

struct RequestData {
    message: User<u8>,
    index: u32,
    own: u64,
    len: u64,
    done: User<u64>,
}

impl RequestData {
    fn exchange(&self, port: Handle, writes: bool) -> Reply {
        const ENTRIES_AT: usize = 8;
        const ENTRY_LEN: usize = 0x10;
        const ROOM_AT: usize = 8;
        port_of(port)?;
        let request = answered(&MessageAt::classic(self.message).read()?)?;
        let data = request.data();
        let table = usize::from(request.data_offset())
            .checked_sub(HEADER_LEN)
            .and_then(|at| data.get(at..))
            .ok_or(NtStatus::INVALID_PARAMETER)?;
        let client = Session::current()
            .process(request.writer().process as u32)
            .ok_or(NtStatus::INVALID_CID)?;
        let half = |at: usize| {
            let bytes = table.get(at..)?.first_chunk()?;
            Some(u32::from_le_bytes(*bytes))
        };
        let entry = ENTRIES_AT + self.index as usize * ENTRY_LEN;
        let base = table
            .get(entry..)
            .and_then(|entry| entry.first_chunk())
            .map(|base| u64::from_le_bytes(*base));
        let (Some(count), Some(base), Some(room)) = (half(0), base, half(entry + ROOM_AT)) else {
            return Err(NtStatus::INVALID_PARAMETER);
        };
        if self.index >= count || self.len > room.into() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        exchange(&client, (self.own, base), self.len, self.done, writes)
    }
}

pub(super) fn read_request_data(
    port: Handle,
    message: User<u8>,
    index: u32,
    own: u64,
    len: u64,
    done: User<u64>,
) -> Reply {
    RequestData {
        message,
        index,
        own,
        len,
        done,
    }
    .exchange(port, false)
}

pub(super) fn write_request_data(
    port: Handle,
    message: User<u8>,
    index: u32,
    own: u64,
    len: u64,
    done: User<u64>,
) -> Reply {
    RequestData {
        message,
        index,
        own,
        len,
        done,
    }
    .exchange(port, true)
}

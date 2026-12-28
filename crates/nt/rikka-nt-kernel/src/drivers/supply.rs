use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Once;
use std::thread::Builder;

use rikka_nt_shared::{Private, spawn};

use super::notices;

const MESSAGE_ROOM: usize = 8192;
const SUBJECT: &[u8] = b"SUBSYSTEM=power_supply";

fn listen() -> io::Result<OwnedFd> {
    const KERNEL_EVENTS: u32 = 1;
    let kind = libc::SOCK_DGRAM | libc::SOCK_CLOEXEC;
    let socket = unsafe { libc::socket(libc::AF_NETLINK, kind, libc::NETLINK_KOBJECT_UEVENT) };
    if socket < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(socket) };
    let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    address.nl_family = libc::AF_NETLINK as u16;
    address.nl_groups = KERNEL_EVENTS;
    let len = size_of_val(&address) as u32;
    let bound = unsafe { libc::bind(socket.as_raw_fd(), (&raw const address).cast(), len) };
    if bound < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(socket)
}

fn next(socket: &OwnedFd, message: &mut [u8]) -> io::Result<usize> {
    let to = message.as_mut_ptr().cast();
    loop {
        let len = unsafe { libc::recv(socket.as_raw_fd(), to, message.len(), 0) };
        if let Ok(len) = usize::try_from(len) {
            return Ok(len);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn follow() -> io::Result<()> {
    let _private = Private::enter();
    let socket = listen()?;
    let mut message = [0; MESSAGE_ROOM];
    loop {
        let len = next(&socket, &mut message)?;
        if message[..len]
            .split(|&byte| byte == 0)
            .any(|field| field == SUBJECT)
        {
            notices::power_changed();
        }
    }
}

pub(super) fn follow_once() {
    static FOLLOWS: Once = Once::new();
    FOLLOWS.call_once(|| {
        let thread = Builder::new().name("rikka-nt-supply".to_owned());
        let work = || {
            if let Err(error) = follow() {
                tracing::warn!("failed to follow the power supply: {error}");
            }
        };
        if let Err(error) = spawn(thread, work) {
            tracing::warn!("failed to follow the power supply: {error}");
        }
    });
}

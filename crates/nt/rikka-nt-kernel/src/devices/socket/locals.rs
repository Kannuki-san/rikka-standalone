use rikka_nt_abi::NtStatus;

use super::address::{Address, family_from};
use super::{Reader, failed};
use crate::devices::network;
use crate::io::Progress;

pub(super) fn list(input: &Reader<'_>) -> Result<Progress, NtStatus> {
    const FAMILY_LEN: usize = 2;
    const PORT_LEN: usize = 2;
    let windows = u16::from_le_bytes(input.bytes(0)?);
    let family = family_from(windows.into())?;
    let locals = network::local_addresses(family).map_err(|_| NtStatus::UNSUCCESSFUL)?;
    let mut bytes = (locals.len() as u32).to_le_bytes().to_vec();
    for local in locals {
        let mut address = [0; 32];
        address[..FAMILY_LEN].copy_from_slice(&windows.to_le_bytes());
        let at = FAMILY_LEN + PORT_LEN + if family == libc::AF_INET6 { 4 } else { 0 };
        address[at..at + local.address.len()].copy_from_slice(&local.address);
        let len = if family == libc::AF_INET6 {
            address[24..28].copy_from_slice(&local.scope.to_le_bytes());
            size_of::<libc::sockaddr_in6>()
        } else {
            size_of::<libc::sockaddr_in>()
        };
        let told = &address[FAMILY_LEN..len];
        bytes.extend((told.len() as u16).to_le_bytes());
        bytes.extend(windows.to_le_bytes());
        bytes.extend(told);
    }
    Ok(Progress::done(bytes))
}

pub(super) fn route(input: &Reader<'_>) -> Result<Progress, NtStatus> {
    const ANY_PORT: u16 = 9;
    let to = Address::from_windows(input.rest(0))?.with_port(ANY_PORT);
    let kind = libc::SOCK_DGRAM | libc::SOCK_CLOEXEC;
    let file = super::made(unsafe { libc::socket(to.family(), kind, 0) })?;
    use std::os::fd::AsRawFd;
    if unsafe { libc::connect(file.as_raw_fd(), to.pointer(), to.len()) } != 0 {
        return Err(failed());
    }
    let (from, _) =
        Address::filled(|at, len| unsafe { libc::getsockname(file.as_raw_fd(), at, len) })
            .map_err(|_| failed())?;
    Ok(Progress::done(from.with_port(0).to_windows()))
}

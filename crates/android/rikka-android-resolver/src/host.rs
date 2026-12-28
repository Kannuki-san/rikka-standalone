use std::ffi::{CStr, CString, c_char};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::ptr;

const LONGEST_NAME: usize = 1025;
/// What flags mean the same in both C libraries: passive, with the full name,
/// and only for numbers.
const SAME_FLAGS: i32 = 0x7;
/// Flags of Android and of the host that mean the same.
const FLAGS: [(i32, i32); 4] = [
    (0x8, libc::AI_NUMERICSERV),
    (0x100, libc::AI_ALL),
    (0x400, libc::AI_ADDRCONFIG),
    (0x800, libc::AI_V4MAPPED),
];

/// What a program wants of the addresses, where -1 stands for nothing.
#[derive(Debug)]
pub(crate) struct Hints {
    pub(crate) flags: i32,
    pub(crate) family: i32,
    pub(crate) kind: i32,
    pub(crate) protocol: i32,
}

#[derive(Debug)]
pub(crate) struct Address {
    pub(crate) flags: i32,
    pub(crate) family: i32,
    pub(crate) kind: i32,
    pub(crate) protocol: i32,
    /// The bytes of a `sockaddr`.
    pub(crate) place: Vec<u8>,
    pub(crate) name: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Host {
    pub(crate) name: String,
    pub(crate) addresses: Vec<IpAddr>,
}

fn host_flags(android: i32) -> i32 {
    let same = android & SAME_FLAGS;
    let others = FLAGS.iter().filter(|(flag, _)| android & flag != 0);
    others.fold(same, |flags, (_, flag)| flags | flag)
}

/// Asks the host for all addresses of a name.
pub(crate) fn addresses(
    name: Option<&str>,
    service: Option<&str>,
    hints: &Hints,
) -> Result<Vec<Address>, i32> {
    let text = |text: Option<&str>| text.map(CString::new).transpose();
    let (Ok(name), Ok(service)) = (text(name), text(service)) else {
        return Err(libc::EAI_NONAME);
    };
    let mut wanted = unsafe { std::mem::zeroed::<libc::addrinfo>() };
    let is_given = hints.family >= 0;
    if is_given {
        wanted.ai_flags = host_flags(hints.flags);
        wanted.ai_family = hints.family;
        wanted.ai_socktype = hints.kind;
        wanted.ai_protocol = hints.protocol;
    }
    let start = |text: &Option<CString>| text.as_ref().map_or(ptr::null(), |text| text.as_ptr());
    let mut list = ptr::null_mut();
    let wanted = if is_given {
        &raw const wanted
    } else {
        ptr::null()
    };
    let failed = unsafe { libc::getaddrinfo(start(&name), start(&service), wanted, &mut list) };
    if failed != 0 {
        return Err(failed);
    }
    let mut found = Vec::new();
    let mut next = list;
    while let Some(address) = unsafe { next.as_ref() } {
        let place = address.ai_addr.cast::<u8>();
        found.push(Address {
            flags: 0,
            family: address.ai_family,
            kind: address.ai_socktype,
            protocol: address.ai_protocol,
            place: unsafe { std::slice::from_raw_parts(place, address.ai_addrlen as usize) }
                .to_vec(),
            name: unsafe { address.ai_canonname.as_ref() }.map(|name| unsafe { owned(name) }),
        });
        next = address.ai_next;
    }
    unsafe { libc::freeaddrinfo(list) };
    Ok(found)
}

unsafe fn owned(text: *const c_char) -> String {
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

fn address_in(place: &[u8]) -> Option<IpAddr> {
    /// Behind the family and the port, and for longer ones behind the flow too.
    const SHORT: usize = 4;
    const LONG: usize = 8;
    let family = i32::from(u16::from_ne_bytes(*place.first_chunk()?));
    match family {
        libc::AF_INET => {
            let bytes: &[u8; 4] = place.get(SHORT..)?.first_chunk()?;
            Some(Ipv4Addr::from(*bytes).into())
        }
        libc::AF_INET6 => {
            let bytes: &[u8; 16] = place.get(LONG..)?.first_chunk()?;
            Some(Ipv6Addr::from(*bytes).into())
        }
        _ => None,
    }
}

pub(crate) fn by_name(name: &str, family: i32) -> Option<Host> {
    let hints = Hints {
        flags: libc::AI_CANONNAME,
        family,
        kind: libc::SOCK_STREAM,
        protocol: 0,
    };
    let found = addresses(Some(name), None, &hints).ok()?;
    let full_name = found.iter().find_map(|address| address.name.clone());
    let addresses: Vec<_> = found
        .iter()
        .filter_map(|address| address_in(&address.place))
        .collect();
    (!addresses.is_empty()).then(|| Host {
        name: full_name.unwrap_or_else(|| name.to_owned()),
        addresses,
    })
}

pub(crate) fn by_address(address: IpAddr) -> Option<Host> {
    let mut name = [0; LONGEST_NAME];
    let failed = match SocketAddr::new(address, 0) {
        SocketAddr::V4(address) => {
            let mut place = unsafe { std::mem::zeroed::<libc::sockaddr_in>() };
            place.sin_family = libc::AF_INET as u16;
            place.sin_addr.s_addr = u32::from_ne_bytes(address.ip().octets());
            unsafe { name_of(&place, &mut name) }
        }
        SocketAddr::V6(address) => {
            let mut place = unsafe { std::mem::zeroed::<libc::sockaddr_in6>() };
            place.sin6_family = libc::AF_INET6 as u16;
            place.sin6_addr.s6_addr = address.ip().octets();
            unsafe { name_of(&place, &mut name) }
        }
    };
    (failed == 0).then(|| Host {
        name: unsafe { owned(name.as_ptr()) },
        addresses: vec![address],
    })
}

unsafe fn name_of<T>(place: &T, name: &mut [c_char; LONGEST_NAME]) -> i32 {
    unsafe {
        libc::getnameinfo(
            (&raw const *place).cast(),
            size_of::<T>() as u32,
            name.as_mut_ptr(),
            name.len() as u32,
            ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        )
    }
}

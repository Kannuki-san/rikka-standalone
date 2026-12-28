use std::collections::BTreeSet;
use std::ffi::CStr;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::OwnedFd;
use std::path::Path;

use rikka_android_resolver::servers;
use rikka_android_types::{LinkAddress, LinkProperties};
use rustix::net::netlink::SocketAddrNetlink;
use rustix::net::{AddressFamily, RecvFlags, SocketFlags, SocketType};

const ROUTES: &str = "/proc/net/route";
const LONG_ROUTES: &str = "/proc/net/ipv6_route";
const INTERFACES: &str = "/sys/class/net";

/// The way this machine reaches others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) is_wireless: bool,
    pub(crate) properties: LinkProperties,
}

/// The interface, gateway and cost of a route to everywhere.
struct Way {
    interface: String,
    gateway: Option<IpAddr>,
    cost: u32,
}

fn short_ways(text: &str) -> impl Iterator<Item = Way> {
    text.lines().skip(1).filter_map(|line| {
        let words: Vec<_> = line.split_whitespace().collect();
        let &[interface, to, gateway, _, _, _, cost, mask, ..] = words.as_slice() else {
            return None;
        };
        let is_anywhere = to == "00000000" && mask == "00000000";
        let gateway = u32::from_str_radix(gateway, 16)
            .ok()
            .filter(|gateway| *gateway != 0);
        is_anywhere.then(|| Way {
            interface: interface.to_owned(),
            gateway: gateway.map(|gateway| Ipv4Addr::from(gateway.to_ne_bytes()).into()),
            cost: cost.parse().unwrap_or(u32::MAX),
        })
    })
}

fn long_ways(text: &str) -> impl Iterator<Item = Way> {
    text.lines().filter_map(|line| {
        const LOOPBACK: &str = "lo";
        let words: Vec<_> = line.split_whitespace().collect();
        let &[_, prefix_len, _, _, gateway, cost, _, _, _, interface] = words.as_slice() else {
            return None;
        };
        let gateway = u128::from_str_radix(gateway, 16)
            .ok()
            .filter(|gateway| *gateway != 0);
        (prefix_len == "00" && interface != LOOPBACK).then(|| Way {
            interface: interface.to_owned(),
            gateway: gateway.map(|gateway| Ipv6Addr::from(gateway).into()),
            cost: u32::from_str_radix(cost, 16).unwrap_or(u32::MAX),
        })
    })
}

fn addresses(interface: &str) -> io::Result<Vec<LinkAddress>> {
    let mut list = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut found = Vec::new();
    let mut next = list;
    while let Some(entry) = unsafe { next.as_ref() } {
        next = entry.ifa_next;
        let name = unsafe { CStr::from_ptr(entry.ifa_name) };
        if name.to_bytes() != interface.as_bytes() {
            continue;
        }
        let read = |place| unsafe { address_at(place) };
        if let (Some(address), Some(mask)) = (read(entry.ifa_addr), read(entry.ifa_netmask)) {
            let prefix_len = match mask {
                IpAddr::V4(mask) => mask.to_bits().count_ones(),
                IpAddr::V6(mask) => mask.to_bits().count_ones(),
            };
            found.push(LinkAddress {
                address,
                prefix_len: prefix_len as u8,
            });
        }
    }
    unsafe { libc::freeifaddrs(list) };
    Ok(found)
}

unsafe fn address_at(place: *const libc::sockaddr) -> Option<IpAddr> {
    let family = unsafe { place.as_ref() }?.sa_family;
    match i32::from(family) {
        libc::AF_INET => {
            let place = place.cast::<libc::sockaddr_in>();
            Some(Ipv4Addr::from(unsafe { (*place).sin_addr.s_addr }.to_ne_bytes()).into())
        }
        libc::AF_INET6 => {
            let place = place.cast::<libc::sockaddr_in6>();
            Some(Ipv6Addr::from(unsafe { (*place).sin6_addr.s6_addr }).into())
        }
        _ => None,
    }
}

impl Link {
    /// Looks at how the machine is connected now, if it is.
    pub(crate) fn current() -> io::Result<Option<Self>> {
        let long = fs::read_to_string(LONG_ROUTES).unwrap_or_default();
        let ways: Vec<_> = short_ways(&fs::read_to_string(ROUTES)?)
            .chain(long_ways(&long))
            .collect();
        let Some(best) = ways.iter().min_by_key(|way| way.cost) else {
            return Ok(None);
        };
        let interface = best.interface.clone();
        let gateways = ways.iter().filter(|way| way.interface == interface);
        let gateways: BTreeSet<_> = gateways.filter_map(|way| way.gateway).collect();
        let is_wireless = Path::new(INTERFACES)
            .join(&interface)
            .join("wireless")
            .exists();
        Ok(Some(Self {
            is_wireless,
            properties: LinkProperties {
                addresses: addresses(&interface)?,
                interface,
                gateways: gateways.into_iter().collect(),
                name_servers: servers(),
            },
        }))
    }
}

/// Hears from the kernel when the machine is connected in another way.
#[derive(Debug)]
pub(crate) struct Changes(OwnedFd);

impl Changes {
    pub(crate) fn watch() -> io::Result<Self> {
        const GROUPS: u32 = (libc::RTMGRP_LINK
            | libc::RTMGRP_IPV4_IFADDR
            | libc::RTMGRP_IPV4_ROUTE
            | libc::RTMGRP_IPV6_IFADDR
            | libc::RTMGRP_IPV6_ROUTE) as u32;
        let socket = rustix::net::socket_with(
            AddressFamily::NETLINK,
            SocketType::RAW,
            SocketFlags::CLOEXEC,
            None,
        )?;
        rustix::net::bind(&socket, &SocketAddrNetlink::new(0, GROUPS))?;
        Ok(Self(socket))
    }

    /// Waits for a change, and takes in all that came with it.
    pub(crate) fn wait(&self) -> io::Result<()> {
        let mut message = [0; 8192];
        rustix::net::recv(&self.0, &mut message[..], RecvFlags::empty())?;
        while rustix::net::recv(&self.0, &mut message[..], RecvFlags::DONTWAIT).is_ok() {}
        Ok(())
    }
}

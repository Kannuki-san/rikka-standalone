use std::net::{IpAddr, Ipv6Addr};

use rikka_android_binder::{Error, Parcelable, Reader, Result, Writer};

use crate::codec::parcelables;
use crate::codecs::{Always, Bool, Int, List, Long, Maybe, Named, Text};
use crate::intent::Unknown;
use crate::{Bundle, JavaClass, Variant};

parcelables! {
    /// A network programs can use, by its number.
    Network {
        number: Int,
        bypasses_private_names: Bool,
    }

    /// What older programs ask about a network.
    NetworkInfo {
        kind: Int,
        subkind: Int,
        kind_name: Text,
        subkind_name: Text,
        state: Text,
        detailed_state: Text,
        is_failover: Bool,
        is_available: Bool,
        is_roaming: Bool,
        reason: Text,
        extra: Text,
    }

    /// Users in a row, the first and the last.
    UserRange {
        first: Int,
        last: Int,
    }

    /// What a network can do, or what a program wants it to.
    NetworkCapabilities {
        capabilities: Long,
        forbidden: Long,
        transports: Long,
        upload: Int,
        download: Int,
        specifier: Named<Unknown>,
        transport: Named<Unknown>,
        signal: Int,
        users: List<Named<UserRange>>,
        allowed_users: List<Int>,
        wireless_name: Text,
        has_broken_private_names: Bool,
        administrators: List<Int>,
        owner: Int,
        requestor: Int,
        requesting_package: Text,
        subscriptions: List<Int>,
        underlying: List<Maybe<Network>>,
        enterprise: Int,
        reservation: Int,
        matches_other_threads: Bool,
    }

    /// A wish for a network, which whoever asked is told about.
    NetworkRequest {
        capabilities: Always<NetworkCapabilities>,
        legacy_kind: Int,
        number: Int,
        kind: Text,
    }
}

macro_rules! named {
    ($($kind:ident: $class:literal,)*) => {
        $(impl JavaClass for $kind {
            const NAME: &'static str = $class;
        })*
    };
}

named! {
    Network: "android.net.Network",
    UserRange: "android.net.UidRange",
    NetworkCapabilities: "android.net.NetworkCapabilities",
    NetworkRequest: "android.net.NetworkRequest",
    LinkProperties: "android.net.LinkProperties",
}

/// An address of this machine in a network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkAddress {
    pub address: IpAddr,
    pub prefix_len: u8,
}

/// How a network is connected.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkProperties {
    pub interface: String,
    pub addresses: Vec<LinkAddress>,
    pub gateways: Vec<IpAddr>,
    pub name_servers: Vec<IpAddr>,
}

const UNIVERSE: i32 = 0;
const LINK: i32 = 253;
const HOST: i32 = 254;
const PERMANENT: i32 = 0x80;
const UNICAST: i32 = 1;

fn octets(address: &IpAddr) -> Vec<u8> {
    match address {
        IpAddr::V4(address) => address.octets().to_vec(),
        IpAddr::V6(address) => address.octets().to_vec(),
    }
}

fn is_local(address: &Ipv6Addr) -> bool {
    address.segments()[0] & 0xffc0 == 0xfe80
}

fn write_address(parcel: &mut Writer, address: &IpAddr) {
    parcel.bytes(Some(&octets(address)));
    if address.is_ipv6() {
        parcel.bool(false);
    }
}

impl LinkAddress {
    fn write(self, parcel: &mut Writer) {
        const FOREVER: i64 = i64::MAX;
        let scope = match self.address {
            address if address.is_loopback() => HOST,
            IpAddr::V6(address) if is_local(&address) => LINK,
            _ => UNIVERSE,
        };
        parcel.optional_string(Some("android.net.LinkAddress"));
        parcel.bytes(Some(&octets(&self.address)));
        parcel.i32(self.prefix_len.into());
        parcel.i32(PERMANENT);
        parcel.i32(scope);
        (0..2).for_each(|_| parcel.i64(FOREVER));
    }
}

impl Parcelable for LinkProperties {
    fn write(&self, parcel: &mut Writer) {
        parcel.optional_string(Some(&self.interface));
        parcel.list(&self.addresses, |parcel, address| address.write(parcel));
        parcel.list(&self.name_servers, write_address);
        parcel.i32(0);
        parcel.bool(false);
        parcel.optional_string(None);
        parcel.i32(0);
        parcel.optional_string(None);
        parcel.bytes(None);
        parcel.i32(0);
        parcel.optional_string(None);
        parcel.list(&self.gateways, |parcel, gateway| {
            let anywhere = vec![0; octets(gateway).len()];
            parcel.optional_string(Some("android.net.RouteInfo"));
            parcel.optional_string(Some("android.net.IpPrefix"));
            parcel.bytes(Some(&anywhere));
            parcel.i32(0);
            parcel.bytes(Some(&octets(gateway)));
            parcel.optional_string(Some(&self.interface));
            parcel.i32(UNICAST);
            parcel.i32(0);
        });
        let (has_proxy, stacked_links, wakes_over_network) = (false, 0, false);
        parcel.bool(has_proxy);
        parcel.optional_string(None);
        parcel.i32(stacked_links);
        parcel.bool(wakes_over_network);
        (0..2).for_each(|_| parcel.optional_string(None));
    }

    fn read(_: &mut Reader) -> Result<Self> {
        Err(Error::Parcel)
    }
}

/// Something a program is told over its `Messenger`.
#[derive(Clone, Debug, Default)]
pub struct Message {
    pub what: i32,
    pub first: i32,
    pub second: i32,
    pub data: Bundle,
}

impl Message {
    /// Adds an object, under the name Android looks for it by.
    #[must_use]
    pub fn with<T: Parcelable + JavaClass>(mut self, value: &T) -> Self {
        let mut contents = Writer::new();
        value.write(&mut contents);
        let name = T::NAME.rsplit('.').next().unwrap_or(T::NAME);
        let class = T::NAME.to_owned();
        self.data = self
            .data
            .with(name, Variant::Parcelable { class, contents });
        self
    }

    pub fn write(&self, parcel: &mut Writer) {
        const NOBODY: i32 = -1;
        let has_object = false;
        parcel.i32(self.what);
        parcel.i32(self.first);
        parcel.i32(self.second);
        parcel.bool(has_object);
        parcel.i64(0);
        self.data.write(parcel);
        parcel.binder(None);
        (0..2).for_each(|_| parcel.i32(NOBODY));
    }
}

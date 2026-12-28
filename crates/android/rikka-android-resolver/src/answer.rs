use std::io;
use std::net::IpAddr;

use crate::host::{Address, Host};

const FOUND: &[u8; 4] = b"222\0";
const FAILED: &[u8; 4] = b"401\0";

/// What a program reads after it has asked.
pub(crate) struct Answer(Vec<u8>);

impl Answer {
    pub(crate) fn failed() -> Self {
        let mut answer = Self(FAILED.to_vec());
        answer.number(0);
        answer
    }

    pub(crate) fn of_addresses(addresses: &[Address]) -> Self {
        let mut answer = Self(FOUND.to_vec());
        for address in addresses {
            answer.number(1);
            answer.number(address.flags as u32);
            answer.number(address.family as u32);
            answer.number(address.kind as u32);
            answer.number(address.protocol as u32);
            answer.bytes(&address.place);
            match &address.name {
                Some(name) => answer.text(name),
                None => answer.number(0),
            }
        }
        answer.number(0);
        answer
    }

    pub(crate) fn of_host(host: &Host) -> Self {
        let mut answer = Self(FOUND.to_vec());
        answer.text(&host.name);
        answer.number(0);
        let is_long = host.addresses.first().is_some_and(IpAddr::is_ipv6);
        let (family, len) = match is_long {
            true => (libc::AF_INET6, 16),
            false => (libc::AF_INET, 4),
        };
        answer.number(family as u32);
        answer.number(len);
        for address in &host.addresses {
            match address {
                IpAddr::V4(address) => answer.bytes(&address.octets()),
                IpAddr::V6(address) => answer.bytes(&address.octets()),
            }
        }
        answer.number(0);
        answer
    }

    pub(crate) fn of_query(result: io::Result<Vec<u8>>) -> Self {
        /// Where a message of DNS says whether it is an error.
        const CODE: usize = 3;
        let mut answer = Self(Vec::new());
        match result {
            Ok(message) => {
                answer.number(message.get(CODE).copied().unwrap_or(0).into());
                answer.bytes(&message);
            }
            Err(error) => {
                let number = error.raw_os_error().unwrap_or(libc::ETIMEDOUT);
                answer.number(-number as u32);
            }
        }
        answer
    }

    pub(crate) fn of_network(network: u32) -> Self {
        let mut answer = Self(FOUND.to_vec());
        answer.number(network);
        answer
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0
    }

    fn number(&mut self, number: u32) {
        self.0.extend(number.to_be_bytes());
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.number(bytes.len() as u32);
        self.0.extend(bytes);
    }

    fn text(&mut self, text: &str) {
        self.number(text.len() as u32 + 1);
        self.0.extend(text.as_bytes());
        self.0.push(0);
    }
}

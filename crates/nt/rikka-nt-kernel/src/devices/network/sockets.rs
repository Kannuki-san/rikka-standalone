use std::collections::HashMap;
use std::fs;

use super::tables::{Counts, Row};
use crate::process::Process;
use crate::services::Fields;
use crate::session::Session;

const ADDRESS_LEN: usize = 28;
const WINDOWS_INET: u16 = 2;
const WINDOWS_INET6: u16 = 23;

struct Endpoint {
    local: Vec<u8>,
    remote: Vec<u8>,
    state: u8,
    process: u32,
}

const STATES: [u32; 11] = [5, 3, 4, 6, 7, 11, 1, 8, 10, 2, 9];
const LISTENING: u32 = 2;
const ESTABLISHED: u32 = 5;

fn address(text: &str) -> Option<Vec<u8>> {
    let (host, port) = text.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let mut words = Vec::new();
    for at in (0..host.len()).step_by(8) {
        let word = u32::from_str_radix(host.get(at..at + 8)?, 16).ok()?;
        words.extend(word.to_ne_bytes());
    }
    let fields = if words.len() == 4 {
        Fields::default()
            .short(WINDOWS_INET)
            .bytes(&port.to_be_bytes())
            .bytes(&words)
    } else {
        Fields::default()
            .short(WINDOWS_INET6)
            .bytes(&port.to_be_bytes())
            .half(0)
            .bytes(&words)
    };
    Some(fields.until(ADDRESS_LEN).into_bytes())
}

fn owners() -> HashMap<u64, u32> {
    let mut owners = HashMap::new();
    for process in Session::current().processes() {
        let host = process.host_id();
        let Ok(files) = fs::read_dir(format!("/proc/{host}/fd")) else {
            continue;
        };
        for file in files.flatten() {
            let inode = fs::read_link(file.path()).ok().and_then(|target| {
                let target = target.to_str()?;
                target
                    .strip_prefix("socket:[")?
                    .strip_suffix(']')?
                    .parse()
                    .ok()
            });
            if let Some(inode) = inode {
                owners.insert(inode, process.id());
            }
        }
    }
    owners
}

fn endpoints(protocol: &str) -> Vec<Endpoint> {
    const INODE: usize = 9;
    let owners = owners();
    let mut found = Vec::new();
    for name in [protocol.to_owned(), format!("{protocol}6")] {
        let text = fs::read_to_string(format!("/proc/net/{name}")).unwrap_or_default();
        found.extend(text.lines().skip(1).filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let inode = words.get(INODE)?.parse().ok()?;
            Some(Endpoint {
                local: address(words.get(1)?)?,
                remote: address(words.get(2)?)?,
                state: u8::from_str_radix(words.get(3)?, 16).ok()?,
                process: owners.get(&inode).copied().unwrap_or(Process::id_of(1)),
            })
        }));
    }
    found
}

pub(super) fn tcp_rows(table: u64) -> Option<Vec<Row>> {
    let is_wanted: fn(u32) -> bool = match table {
        0 => return Some(vec![tcp_statistics()]),
        3 => |_| true,
        4 => |state| state != LISTENING,
        5 => |state| state == LISTENING,
        _ => return None,
    };
    let rows = endpoints("tcp").into_iter().filter_map(|endpoint| {
        let state = *STATES.get(usize::from(endpoint.state).checked_sub(1)?)?;
        is_wanted(state).then(|| Row {
            key: [endpoint.local, endpoint.remote].concat(),
            settable: Vec::new(),
            changing: Fields::default().half(state).until(0x18).into_bytes(),
            fixed: Fields::default()
                .until(0xc)
                .half(endpoint.process)
                .until(0x20)
                .into_bytes(),
        })
    });
    Some(rows.collect())
}

fn tcp_statistics() -> Row {
    let counts = Counts::of("Tcp");
    let half = |name: &str| counts.get(name) as u32;
    let connections = endpoints("tcp")
        .iter()
        .filter(|endpoint| STATES.get(usize::from(endpoint.state) - 1) == Some(&ESTABLISHED))
        .count();
    Row {
        changing: Fields::default()
            .half(half("ActiveOpens"))
            .half(half("PassiveOpens"))
            .half(half("AttemptFails"))
            .half(half("EstabResets"))
            .half(half("CurrEstab"))
            .word(counts.get("InSegs"))
            .word(counts.get("OutSegs"))
            .half(half("RetransSegs"))
            .half(half("OutRsts"))
            .half(half("InErrs"))
            .half(connections as u32)
            .until(0x68)
            .into_bytes(),
        fixed: Fields::default()
            .half(half("RtoAlgorithm"))
            .half(half("RtoMin"))
            .half(half("RtoMax"))
            .half(half("MaxConn"))
            .half(0)
            .into_bytes(),
        ..Row::default()
    }
}

pub(super) fn udp_rows(table: u64) -> Option<Vec<Row>> {
    match table {
        0 => {
            let counts = Counts::of("Udp");
            let statistics = Fields::default()
                .word(counts.get("InDatagrams"))
                .half(counts.get("NoPorts") as u32)
                .half(counts.get("InErrors") as u32)
                .word(counts.get("OutDatagrams"))
                .half(endpoints("udp").len() as u32)
                .until(0x30);
            Some(vec![Row {
                changing: statistics.into_bytes(),
                ..Row::default()
            }])
        }
        1 => {
            let rows = endpoints("udp").into_iter().map(|endpoint| Row {
                key: endpoint.local,
                fixed: Fields::default()
                    .half(endpoint.process)
                    .until(0x20)
                    .into_bytes(),
                ..Row::default()
            });
            Some(rows.collect())
        }
        _ => None,
    }
}

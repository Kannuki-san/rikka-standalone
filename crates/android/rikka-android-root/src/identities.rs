use std::fs;
use std::ops::Range;

use crate::{Error, Result};

/// The user that owns Android itself.
pub const ROOT: u32 = 0;
/// The user the services of Android run as, who is the person outside.
pub const SYSTEM: u32 = 1000;
/// The group of programs that look after the media all apps share.
pub const MEDIA_GROUP: u32 = 1023;
/// The first user of an installed app.
pub const APP_START: u32 = 10_000;
/// The first user of a service that runs apart from its app.
pub const ISOLATED_START: u32 = 90_000;

const USERS: &str = "/etc/subuid";
const GROUPS: &str = "/etc/subgid";

/// Users and groups of Android that programs run as: those of the system and
/// of apps, the groups their caches and shared files have, and isolated ones.
const RANGES: [Range<u32>; 3] = [0..30_000, 50_000..60_000, 90_000..100_000];

/// Which users and groups outside stand for those of Android.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identities {
    users: Vec<Extent>,
    groups: Vec<Extent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Extent {
    inside: u32,
    outside: u32,
    count: u32,
}

impl Identities {
    /// Reads which subordinate ids the calling person may use.
    pub fn of_person() -> Result<Self> {
        let user = unsafe { libc::getuid() };
        let group = unsafe { libc::getgid() };
        let name = name_of(user);
        let read = |file: &'static str, own| {
            let text = fs::read_to_string(file).map_err(|error| Error::Read(file.into(), error))?;
            parse(&text, name.as_deref(), user, own).ok_or(Error::Identities(file))
        };
        Ok(Self {
            users: read(USERS, user)?,
            groups: read(GROUPS, group)?,
        })
    }

    /// Takes the ids from the texts of `/etc/subuid` and `/etc/subgid`, for a
    /// person with this name, user and group. There is nothing if they are too
    /// few.
    pub fn parse(users: &str, groups: &str, name: &str, user: u32, group: u32) -> Option<Self> {
        Some(Self {
            users: parse(users, Some(name), user, user)?,
            groups: parse(groups, Some(name), user, group)?,
        })
    }

    /// What `newuidmap` is told: first user inside, first outside and count, for
    /// each run of them.
    pub fn user_arguments(&self) -> Vec<String> {
        arguments(&self.users)
    }

    /// The same for `newgidmap` and groups.
    pub fn group_arguments(&self) -> Vec<String> {
        arguments(&self.groups)
    }
}

fn first_range(text: &str, name: Option<&str>, id: u32) -> Option<u32> {
    let needed: u32 = RANGES.iter().map(|range| range.end - range.start).sum();
    text.lines().find_map(|line| {
        let mut parts = line.trim().split(':');
        let owner = parts.next()?;
        if Some(owner) != name && owner.parse() != Ok(id) {
            return None;
        }
        let start: u32 = parts.next()?.parse().ok()?;
        let count: u32 = parts.next()?.parse().ok()?;
        (count >= needed && start.checked_add(needed).is_some()).then_some(start)
    })
}

fn parse(text: &str, name: Option<&str>, user: u32, own: u32) -> Option<Vec<Extent>> {
    first_range(text, name, user).map(|start| extents(start, own))
}

fn extents(start: u32, own: u32) -> Vec<Extent> {
    let mut outside = start;
    let mut extents = Vec::new();
    for range in RANGES {
        let mut add = |inside: Range<u32>, outside| {
            extents.push(Extent {
                inside: inside.start,
                outside,
                count: inside.end - inside.start,
            });
        };
        if range.contains(&SYSTEM) {
            add(range.start..SYSTEM, outside);
            add(SYSTEM..SYSTEM + 1, own);
            add(SYSTEM + 1..range.end, outside + SYSTEM + 1 - range.start);
        } else {
            add(range.clone(), outside);
        }
        outside += range.end - range.start;
    }
    extents
}

fn arguments(extents: &[Extent]) -> Vec<String> {
    extents
        .iter()
        .flat_map(|extent| [extent.inside, extent.outside, extent.count])
        .map(|number| number.to_string())
        .collect()
}

fn name_of(user: u32) -> Option<String> {
    let entry = unsafe { libc::getpwuid(user).as_ref() }?;
    let name = unsafe { std::ffi::CStr::from_ptr(entry.pw_name) };
    name.to_str().ok().map(str::to_owned)
}

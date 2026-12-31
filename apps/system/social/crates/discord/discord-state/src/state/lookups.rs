use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Default)]
pub(super) struct Lookups {
    guilds: HashMap<String, Lookup>,
}

#[derive(Default)]
struct Lookup {
    known: HashSet<String>,
    asked: BTreeSet<String>,
    waiting: BTreeSet<String>,
    held_until: Option<i64>,
}

impl Lookup {
    fn settle(&mut self, user: &str) {
        self.asked.remove(user);
        self.waiting.remove(user);
    }

    fn release(&mut self, now: i64) -> Vec<String> {
        if self.held_until.is_some_and(|until| until > now) {
            return Vec::new();
        }
        self.held_until = None;
        let released: Vec<String> = std::mem::take(&mut self.waiting).into_iter().collect();
        self.asked.extend(released.iter().cloned());
        released
    }
}

impl Lookups {
    pub(super) fn learn(&mut self, guild: &str, user: &str) {
        let lookup = self.guild(guild);
        lookup.known.insert(user.to_owned());
        lookup.settle(user);
    }

    pub(super) fn forget(&mut self, guild: &str, user: &str) {
        if let Some(lookup) = self.guilds.get_mut(guild) {
            lookup.known.remove(user);
            lookup.settle(user);
        }
    }

    pub(super) fn forget_guild(&mut self, guild: &str) {
        self.guilds.remove(guild);
    }

    pub(super) fn ask<'a>(
        &mut self,
        guild: &str,
        users: impl Iterator<Item = &'a str>,
        now: i64,
    ) -> Vec<String> {
        let lookup = self.guild(guild);
        for user in users {
            if lookup.known.insert(user.to_owned()) {
                lookup.waiting.insert(user.to_owned());
            }
        }
        lookup.release(now)
    }

    pub(super) fn refused(&mut self, guild: &str, until: i64) {
        let lookup = self.guild(guild);
        lookup.waiting.append(&mut lookup.asked);
        lookup.held_until = Some(until);
    }

    pub(super) fn due(&mut self, now: i64) -> Vec<(String, Vec<String>)> {
        self.guilds
            .iter_mut()
            .filter(|(_, lookup)| !lookup.waiting.is_empty())
            .map(|(guild, lookup)| (guild.clone(), lookup.release(now)))
            .filter(|(_, users)| !users.is_empty())
            .collect()
    }

    fn guild(&mut self, guild: &str) -> &mut Lookup {
        self.guilds.entry(guild.to_owned()).or_default()
    }
}

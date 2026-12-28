use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

pub(crate) const ROOT: u64 = 1;

#[derive(Debug)]
struct Node {
    parent: u64,
    name: OsString,
    /// How often the kernel was told of it and has not forgotten it.
    known: u64,
}

/// The files the kernel knows, by the numbers it was told.
#[derive(Debug, Default)]
pub(crate) struct Nodes {
    nodes: BTreeMap<u64, Node>,
    numbers: HashMap<(u64, OsString), u64>,
    last: u64,
}

impl Nodes {
    /// The path of a file, unless it is gone.
    pub(crate) fn path(&self, number: u64) -> Option<PathBuf> {
        let mut names = Vec::new();
        let mut at = number;
        while at != ROOT {
            let node = self.nodes.get(&at)?;
            names.push(node.name.as_os_str());
            at = node.parent;
        }
        Some(names.into_iter().rev().collect())
    }

    /// The number of a file the kernel is told of.
    pub(crate) fn tell(&mut self, parent: u64, name: &OsStr) -> u64 {
        let key = (parent, name.to_owned());
        if let Some(number) = self.numbers.get(&key) {
            if let Some(node) = self.nodes.get_mut(number) {
                node.known += 1;
            }
            return *number;
        }
        self.last = self.last.max(ROOT) + 1;
        let node = Node {
            parent,
            name: name.to_owned(),
            known: 1,
        };
        self.nodes.insert(self.last, node);
        self.numbers.insert(key, self.last);
        self.last
    }

    pub(crate) fn forget(&mut self, number: u64, times: u64) {
        let Some(node) = self.nodes.get_mut(&number) else {
            return;
        };
        node.known = node.known.saturating_sub(times);
        if node.known > 0 {
            return;
        }
        if let Some(node) = self.nodes.remove(&number) {
            let key = (node.parent, node.name);
            if self.numbers.get(&key) == Some(&number) {
                self.numbers.remove(&key);
            }
        }
    }

    /// Notes that nothing has a name any more. The number stays with those who
    /// have the file open.
    pub(crate) fn remove(&mut self, parent: u64, name: &OsStr) {
        self.numbers.remove(&(parent, name.to_owned()));
    }

    pub(crate) fn rename(&mut self, from: (u64, &OsStr), to: (u64, &OsStr)) {
        self.remove(to.0, to.1);
        let Some(number) = self.numbers.remove(&(from.0, from.1.to_owned())) else {
            return;
        };
        if let Some(node) = self.nodes.get_mut(&number) {
            node.parent = to.0;
            node.name = to.1.to_owned();
        }
        self.numbers.insert((to.0, to.1.to_owned()), number);
    }
}

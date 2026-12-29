#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Valid {
    All,
    Low(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) guest: u8,
    pub(crate) is_dirty: bool,
    pub(crate) valid: Valid,
    pub(crate) used: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bank {
    pub(crate) held: Vec<Option<Held>>,
    pinned: Vec<bool>,
    last: Vec<u32>,
    clock: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Taken {
    pub(crate) host: usize,
    pub(crate) evicted: Option<Held>,
    pub(crate) is_new: bool,
}

pub(crate) const WHOLE: u8 = 4;

impl Bank {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            held: vec![None; len],
            pinned: vec![false; len],
            last: vec![0; len],
            clock: 0,
        }
    }

    pub(crate) fn find(&self, guest: u8) -> Option<usize> {
        self.held
            .iter()
            .position(|held| held.is_some_and(|held| held.guest == guest))
    }

    pub(crate) fn take(&mut self, guest: u8) -> Taken {
        self.clock += 1;
        let found = self.find(guest);
        let host = found.unwrap_or_else(|| {
            let hosts = 0..self.held.len();
            hosts
                .filter(|host| !self.pinned[*host])
                .min_by_key(|host| (self.held[*host].is_some(), self.last[*host]))
                .unwrap_or(0)
        });
        self.pinned[host] = true;
        self.last[host] = self.clock;
        let evicted = match found {
            Some(_) => None,
            None => self.held[host].replace(Held {
                guest,
                is_dirty: false,
                valid: Valid::All,
                used: WHOLE,
            }),
        };
        Taken {
            host,
            evicted,
            is_new: found.is_none(),
        }
    }

    pub(crate) fn get(&mut self, host: usize) -> Option<&mut Held> {
        self.held[host].as_mut()
    }

    pub(crate) fn unpin(&mut self) {
        self.pinned.fill(false);
    }

    pub(crate) fn forget(&mut self, host: usize) {
        self.held[host] = None;
    }

    pub(crate) fn all(&self) -> impl Iterator<Item = (usize, Held)> {
        let held = self.held.iter().enumerate();
        held.filter_map(|(host, held)| Some((host, (*held)?)))
    }
}

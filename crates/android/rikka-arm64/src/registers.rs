/// How much of a register of the host stands for the one of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Valid {
    All,
    /// Only the lowest bytes, two to the power of this many. The others of the
    /// program are zero, but those of the host may be anything.
    Low(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) guest: u8,
    /// Whether memory has an older value.
    pub(crate) is_dirty: bool,
    pub(crate) valid: Valid,
    /// How many of the lowest bytes may be anything but zero, as a power of two.
    pub(crate) used: u8,
}

/// Which registers of the host stand for which of the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bank {
    pub(crate) held: Vec<Option<Held>>,
    pinned: Vec<bool>,
    last: Vec<u32>,
    clock: u32,
}

/// What has to be done to have a register.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Taken {
    pub(crate) host: usize,
    /// What has to make room for it.
    pub(crate) evicted: Option<Held>,
    pub(crate) is_new: bool,
}

/// The size that stands for a whole vector.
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

    /// Finds a register for one of the program, and keeps it until the end of
    /// the instruction.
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

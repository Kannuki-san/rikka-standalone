/// How many processors a group of Windows has at most.
pub const PROCESSOR_LIMIT: usize = 64;

/// The numbers programs know the processors by: without gaps from 0 on, in the
/// order of the host's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Numbering {
    hosts: Vec<u32>,
}

impl Numbering {
    /// Numbers the processors of the host that may be used, up to
    /// [`PROCESSOR_LIMIT`].
    #[must_use]
    pub fn new(usable: impl IntoIterator<Item = u32>) -> Self {
        let mut hosts: Vec<u32> = usable.into_iter().collect();
        hosts.sort_unstable();
        hosts.dedup();
        hosts.truncate(PROCESSOR_LIMIT);
        Self { hosts }
    }

    #[must_use]
    pub fn count(&self) -> u32 {
        self.hosts.len() as u32
    }

    /// A bit for each of them.
    #[must_use]
    pub fn all(&self) -> u64 {
        match self.count() {
            0 => 0,
            count => u64::MAX >> (u64::BITS - count),
        }
    }

    /// Whether every processor has the number it has for the host.
    #[must_use]
    pub fn is_of_host(&self) -> bool {
        (0..).zip(&self.hosts).all(|(number, host)| number == *host)
    }

    /// The number of one of the host's processors.
    #[must_use]
    pub fn number(&self, host: u32) -> Option<u32> {
        let number = match self.hosts.get(host as usize) {
            Some(known) if *known == host => host,
            _ => self.hosts.binary_search(&host).ok()? as u32,
        };
        Some(number)
    }

    /// The host's processors, by their numbers.
    #[must_use]
    pub fn hosts(&self) -> &[u32] {
        &self.hosts
    }

    /// The host's processors a mask names.
    pub fn hosts_in(&self, mask: u64) -> impl Iterator<Item = u32> {
        let numbered = self.hosts.iter().enumerate();
        numbered
            .filter(move |(number, _)| mask & 1 << number != 0)
            .map(|(_, host)| *host)
    }

    /// The mask that names these processors of the host, without those that
    /// have no number.
    #[must_use]
    pub fn mask(&self, hosts: impl IntoIterator<Item = u32>) -> u64 {
        hosts
            .into_iter()
            .filter_map(|host| self.number(host))
            .fold(0, |mask, number| mask | 1 << number)
    }
}

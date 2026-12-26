use std::collections::VecDeque;

use crate::query::{Query, Refusal};
use crate::record::{Change, Record, Version};

/// The latest changes of a volume.
#[derive(Debug)]
pub struct Journal {
    id: u64,
    most: u64,
    records: VecDeque<Record>,
    next: u64,
}

impl Journal {
    /// Begins a journal that keeps `most` bytes of records.
    #[must_use]
    pub fn new(id: u64, most: u64) -> Self {
        Self {
            id,
            most,
            records: VecDeque::new(),
            next: 0,
        }
    }

    fn first(&self) -> u64 {
        self.records.front().map_or(self.next, |first| first.number)
    }

    /// Adds a change and returns its number.
    pub fn add(&mut self, change: &Change<'_>) -> u64 {
        let record = Record::new(self.next, change);
        let number = record.number;
        self.next += record.len(Version::Second) as u64;
        self.records.push_back(record);
        while self.next - self.first() > self.most {
            self.records.pop_front();
        }
        number
    }

    /// The record of a file as it is now, with the number of its last change.
    #[must_use]
    pub fn tell(&self, now: &Change<'_>) -> Vec<u8> {
        let mut changes = self.records.iter().rev();
        let last = changes.find(|record| record.file == now.file);
        let number = last.map_or(0, |last| last.number);
        let mut bytes = Vec::new();
        Record::new(number, now).write(Version::Second, &mut bytes);
        bytes
    }

    /// `USN_JOURNAL_DATA` in the longest version that fits, or nothing if none
    /// does.
    #[must_use]
    pub fn describe(&self, room: usize) -> Option<Vec<u8>> {
        const LENS: [usize; 3] = [0x50, 0x40, 0x38];
        const LAST: u64 = i64::MAX as u64 - 0xffff;
        const VERSIONS: u64 = 2 | 3 << 16;
        let len = LENS.into_iter().find(|len| *len <= room)?;
        let growth = self.most / 4;
        let first = self.first();
        let fields = [
            self.id, first, self.next, 0, LAST, self.most, growth, VERSIONS, 0, 0,
        ];
        let mut bytes: Vec<u8> = fields.into_iter().flat_map(u64::to_le_bytes).collect();
        bytes.truncate(len);
        Some(bytes)
    }

    /// The number to go on with and the records a reader wants, as many as fit.
    ///
    /// # Errors
    ///
    /// Fails when the journal cannot answer the question.
    pub fn read(&self, query: &Query, room: usize) -> Result<Vec<u8>, Refusal> {
        if query.journal != self.id || query.start > self.next {
            return Err(Refusal::Invalid);
        }
        if query.start != 0 && query.start < self.first() {
            return Err(Refusal::Forgotten);
        }
        let mut answer = self.next.to_le_bytes().to_vec();
        if room < answer.len() {
            return Err(Refusal::NoRoom);
        }
        let from = self
            .records
            .partition_point(|record| record.number < query.start);
        for record in self.records.range(from..) {
            if !query.wants(record) {
                continue;
            }
            if answer.len() + record.len(query.version) > room {
                if answer.len() == size_of::<u64>() {
                    return Err(Refusal::NoRoom);
                }
                answer[..8].copy_from_slice(&record.number.to_le_bytes());
                break;
            }
            record.write(query.version, &mut answer);
        }
        Ok(answer)
    }
}

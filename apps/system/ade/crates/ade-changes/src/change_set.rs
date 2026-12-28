use rikka_file_edit::{Change, Hunk};
use serde::{Deserialize, Serialize};

const MOST_FILES: usize = 100;
const MOST_LINES: usize = 2_000;
const MOST_BYTES: usize = 512 * 1024;

/// The files one command changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSet {
    pub files: Vec<Change>,
    /// The files past the ones listed.
    #[serde(default, skip_serializing_if = "Unlisted::is_empty")]
    pub unlisted: Unlisted,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unlisted {
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

impl Unlisted {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files == 0
    }
}

impl ChangeSet {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.unlisted.is_empty()
    }

    #[must_use]
    pub fn added(&self) -> usize {
        self.files.iter().map(|file| file.added).sum::<usize>() + self.unlisted.added
    }

    #[must_use]
    pub fn removed(&self) -> usize {
        self.files.iter().map(|file| file.removed).sum::<usize>() + self.unlisted.removed
    }

    pub(crate) fn join(&mut self, other: ChangeSet) {
        for change in other.files {
            self.add(change);
        }
        self.unlisted.files += other.unlisted.files;
        self.unlisted.added += other.unlisted.added;
        self.unlisted.removed += other.unlisted.removed;
    }

    pub(crate) fn add(&mut self, mut change: Change) {
        if self.files.len() >= MOST_FILES {
            self.unlisted.files += 1;
            self.unlisted.added += change.added;
            self.unlisted.removed += change.removed;
            return;
        }
        let (lines, bytes) = self.shown();
        let mut lines = MOST_LINES.saturating_sub(lines);
        let mut bytes = MOST_BYTES.saturating_sub(bytes);
        change.hunks.retain_mut(|hunk| {
            let fitting = hunk
                .lines
                .iter()
                .take(lines)
                .take_while(|line| {
                    let fits = line.text().len() <= bytes;
                    bytes = bytes.saturating_sub(line.text().len());
                    fits
                })
                .count();
            hunk.lines.truncate(fitting);
            lines -= fitting;
            fitting > 0
        });
        self.files.push(change);
    }

    fn shown(&self) -> (usize, usize) {
        let hunks = || self.files.iter().flat_map(|file| &file.hunks);
        let lines = hunks().map(|hunk| hunk.lines.len()).sum();
        let bytes = hunks().map(Hunk::bytes).sum();
        (lines, bytes)
    }
}

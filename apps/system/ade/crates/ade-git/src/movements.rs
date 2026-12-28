use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const LOG: &str = "logs/HEAD";
const MERGED: &str = "commit (merge)";
const OWN: &str = "commit";
const REPLAYED: [&str; 6] = [
    "(pick)",
    "(reword)",
    "(edit)",
    "(squash)",
    "(fixup)",
    "(continue)",
];

const MERGING: &str = "MERGE_HEAD";
const PICKING: &str = "CHERRY_PICK_HEAD";
const REVERTING: &str = "REVERT_HEAD";
const UNDERWAY: [&str; 3] = [MERGING, PICKING, REVERTING];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) from: String,
    pub(crate) to: String,
}

#[derive(Debug)]
pub(crate) struct Movements {
    git_dir: PathBuf,
    read: u64,
    head: Option<String>,
    underway: [Option<String>; 3],
}

impl Movements {
    pub(crate) fn follow(git_dir: &Path) -> Movements {
        let mut movements = Movements {
            git_dir: git_dir.to_owned(),
            read: 0,
            head: None,
            underway: [None, None, None],
        };
        let _earlier = movements.steps();
        movements
    }

    pub(crate) fn steps(&mut self) -> Vec<Step> {
        let mut steps: Vec<Step> = Vec::new();
        for line in self.logged().lines() {
            let (ids, message) = line.split_once('\t').unwrap_or((line, ""));
            let mut ids = ids.split(' ');
            let (Some(from), Some(to)) = (ids.next(), ids.next()) else {
                continue;
            };
            self.head = Some(to.to_owned());
            steps.extend(step(from, to, message));
        }

        for (name, known) in UNDERWAY.into_iter().zip(&mut self.underway) {
            let now = std::fs::read_to_string(self.git_dir.join(name))
                .ok()
                .and_then(|ids| ids.lines().next().map(str::to_owned));
            if let Some(id) = now.as_ref().filter(|_| now != *known) {
                match (name, &self.head) {
                    (MERGING, Some(head)) => steps.push(Step {
                        from: head.clone(),
                        to: id.clone(),
                    }),
                    (PICKING, _) => steps.push(Step {
                        from: format!("{id}^"),
                        to: id.clone(),
                    }),
                    (REVERTING, _) => steps.push(Step {
                        from: id.clone(),
                        to: format!("{id}^"),
                    }),
                    _ => {}
                }
            }
            *known = now;
        }
        steps
    }

    fn logged(&mut self) -> String {
        let read = File::open(self.git_dir.join(LOG)).and_then(|mut log| {
            let length = log.metadata()?.len();
            log.seek(SeekFrom::Start(self.read.min(length)))?;
            let mut added = Vec::new();
            log.read_to_end(&mut added)?;
            let whole = added
                .iter()
                .rposition(|byte| *byte == b'\n')
                .map_or(0, |end| end + 1);
            added.truncate(whole);
            self.read = self.read.min(length) + whole as u64;
            Ok(added)
        });
        String::from_utf8_lossy(&read.unwrap_or_default()).into_owned()
    }
}

fn step(from: &str, to: &str, message: &str) -> Option<Step> {
    let is_first = from.bytes().all(|digit| digit == b'0');
    let action = message.split(':').next().unwrap_or_default();
    if is_first || from == to {
        return None;
    }
    if action == MERGED {
        return Some(Step {
            from: from.to_owned(),
            to: format!("{to}^2"),
        });
    }
    let is_own = action.starts_with(OWN) || REPLAYED.iter().any(|kind| action.contains(kind));
    (!is_own).then(|| Step {
        from: from.to_owned(),
        to: to.to_owned(),
    })
}

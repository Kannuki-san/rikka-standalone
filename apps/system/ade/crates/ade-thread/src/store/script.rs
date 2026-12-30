use std::fs::{File, Metadata};
use std::io::{self, BufRead, BufReader, ErrorKind, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

use super::format::JOURNAL;
use crate::turn::Speaker;

const TAIL: usize = 64;

/// What the person and the model said in one stored thread, in order and without the tool calls
/// between. It is read from the thread's journal and only reads on when that has grown.
#[derive(Debug)]
pub struct Script {
    journal: PathBuf,
    mark: Mark,
    spoken: Vec<String>,
    settled: usize,
    running: Option<Running>,
}

impl Script {
    /// The script of a thread kept in the folder `store`, with nothing read yet.
    #[must_use]
    pub fn of(store: &Path, thread: &str) -> Script {
        Script {
            journal: store.join(thread).join(JOURNAL),
            mark: Mark::default(),
            spoken: Vec::new(),
            settled: 0,
            running: None,
        }
    }

    #[must_use]
    pub fn spoken(&self) -> &[String] {
        &self.spoken
    }

    /// Reads what was written since the last time and answers how many of the first pieces are
    /// still the same. A thread without a journal has said nothing.
    pub fn refresh(&mut self) -> io::Result<usize> {
        let journal = match File::open(&self.journal) {
            Ok(journal) => journal,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.restart(Mark::default());
                return Ok(0);
            }
            Err(error) => return Err(error),
        };
        let metadata = journal.metadata()?;
        if !self.mark.is_in(&journal, &metadata)? {
            self.restart(Mark::new(&metadata));
        }
        if metadata.len() == self.mark.at {
            return Ok(self.spoken.len());
        }
        let kept = self.settled;
        self.spoken.truncate(kept);
        let read = self.read_on(journal);
        self.settled = self.spoken.len();
        if let Some(running) = &self.running {
            self.spoken.extend(running.turn.spoken().cloned());
        }
        read.map(|()| kept)
    }

    fn restart(&mut self, mark: Mark) {
        self.mark = mark;
        self.spoken.clear();
        self.settled = 0;
        self.running = None;
    }

    fn read_on(&mut self, journal: File) -> io::Result<()> {
        let mut journal = BufReader::new(journal);
        journal.seek(SeekFrom::Start(self.mark.at))?;
        let mut line = Vec::new();
        loop {
            line.clear();
            journal.read_until(b'\n', &mut line)?;
            if line.last() != Some(&b'\n') {
                return Ok(());
            }
            self.mark.pass(&line);
            self.hear(&line);
        }
    }

    fn hear(&mut self, line: &[u8]) {
        match serde_json::from_slice::<Said>(line) {
            Ok(Said::Turn(turn)) => {
                self.running = None;
                self.spoken.extend(turn.spoken().cloned());
            }
            Ok(Said::Running(turn)) => self.running = Some(Running { turn, torn: false }),
            Ok(Said::Grown(growth)) => {
                if let Some(running) = &mut self.running {
                    running.grow(growth);
                }
            }
            Ok(Said::Shed) => self.running = None,
            Err(_) => {
                if let Some(running) = &mut self.running {
                    running.torn = true;
                }
            }
        }
    }
}

#[derive(Debug, Default)]
struct Mark {
    file: u64,
    at: u64,
    tail: Vec<u8>,
}

impl Mark {
    fn new(metadata: &Metadata) -> Mark {
        Mark {
            file: metadata.ino(),
            ..Mark::default()
        }
    }

    fn is_in(&self, journal: &File, metadata: &Metadata) -> io::Result<bool> {
        if self.file != metadata.ino() || self.at > metadata.len() {
            return Ok(false);
        }
        let mut tail = vec![0; self.tail.len()];
        journal.read_exact_at(&mut tail, self.at - self.tail.len() as u64)?;
        Ok(tail == self.tail)
    }

    fn pass(&mut self, line: &[u8]) {
        self.at += line.len() as u64;
        self.tail.clear();
        self.tail
            .extend_from_slice(&line[line.len().saturating_sub(TAIL)..]);
    }
}

#[derive(Debug)]
struct Running {
    turn: Words,
    torn: bool,
}

impl Running {
    fn grow(&mut self, growth: MoreWords) {
        if self.torn || growth.kept > self.turn.rounds.len() {
            self.torn = true;
            return;
        }
        self.turn.rounds.truncate(growth.kept);
        self.turn.rounds.extend(growth.rounds);
        match growth.spoken {
            Change::Same => {}
            Change::More(more) => self.turn.text.push_str(&more),
            Change::Now { text } => self.turn.text = text,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Said {
    Turn(Words),
    Running(Words),
    Grown(MoreWords),
    Shed,
}

#[derive(Debug, serde::Deserialize)]
struct Words {
    speaker: Speaker,
    #[serde(default)]
    text: String,
    #[serde(default)]
    rounds: Vec<RoundWords>,
}

impl Words {
    fn spoken(&self) -> impl Iterator<Item = &String> {
        let is_heard = matches!(self.speaker, Speaker::User | Speaker::Model);
        self.rounds
            .iter()
            .map(|round| &round.said)
            .chain([&self.text])
            .filter(move |text| is_heard && !text.trim().is_empty())
    }
}

#[derive(Debug, serde::Deserialize)]
struct RoundWords {
    #[serde(default)]
    said: String,
}

#[derive(serde::Deserialize)]
struct MoreWords {
    kept: usize,
    #[serde(default)]
    rounds: Vec<RoundWords>,
    #[serde(default)]
    spoken: Change,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    #[default]
    Same,
    More(String),
    Now {
        text: String,
    },
}

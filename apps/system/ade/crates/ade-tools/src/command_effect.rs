use std::io::{Read, Seek, SeekFrom};

use ade_changes::ChangeSet;
use serde::{Deserialize, Serialize};

/// What a shell command left behind, told to the person beside its reply.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandEffect {
    #[serde(default, rename = "at", skip_serializing_if = "Option::is_none")]
    pub log: Option<OutputLog>,
    /// What [`Jobs::take_changes`](crate::Jobs::take_changes) calls the command, when it still
    /// runs and so can change more than it did until now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited: Option<u64>,
    #[serde(default, skip_serializing_if = "ChangeSet::is_empty")]
    pub changes: ChangeSet,
}

impl CommandEffect {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.log.is_none() && self.awaited.is_none() && self.changes.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OutputLog(String);

impl OutputLog {
    pub(crate) fn new(path: String) -> OutputLog {
        OutputLog(path)
    }

    #[must_use]
    pub fn path(&self) -> &str {
        &self.0
    }

    pub fn read(&self, most: usize) -> std::io::Result<String> {
        let mut file = std::fs::File::open(&self.0)?;
        let length = file.metadata()?.len();
        let from = length.saturating_sub(u64::try_from(most).unwrap_or(u64::MAX));
        file.seek(SeekFrom::Start(from))?;

        let mut tail = Vec::new();
        file.read_to_end(&mut tail)?;

        let past = match from {
            0 => 0,
            _ => tail
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(0, |line| line + 1),
        };
        let text = String::from_utf8_lossy(&tail[past..]);
        let text = text.trim_end();
        Ok(match from {
            0 => text.to_owned(),
            from => {
                let earlier = from + u64::try_from(past).unwrap_or_default();
                format!("… [{earlier} bytes earlier in {}] …\n{text}", self.0)
            }
        })
    }
}

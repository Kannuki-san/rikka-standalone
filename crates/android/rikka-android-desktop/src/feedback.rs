use std::collections::BTreeMap;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt as _;

use rikka_wayland::DeviceNumber;
use rikka_wayland_client::zwp_linux_dmabuf_feedback_v1::Event;

const ENTRY_LEN: usize = 16;

/// Which buffers the compositor takes, best first.
#[derive(Clone, Debug, Default)]
pub(crate) struct Formats {
    pub(crate) device: Option<DeviceNumber>,
    pub(crate) modifiers: BTreeMap<u32, Vec<u64>>,
}

#[derive(Debug, Default)]
pub(crate) struct Gathering {
    table: Vec<(u32, u64)>,
    formats: Formats,
}

impl Gathering {
    /// Takes in what the compositor tells, and returns everything once it has
    /// told all.
    pub(crate) fn hear(&mut self, event: Event) -> Option<Formats> {
        match event {
            Event::FormatTable { fd, size } => self.table = read_table(fd, size as usize),
            Event::MainDevice { device } => {
                self.formats.device = DeviceNumber::from_wire(&device);
            }
            Event::TrancheFormats { indices } => {
                for index in indices.chunks_exact(2) {
                    let index = usize::from(u16::from_ne_bytes([index[0], index[1]]));
                    let Some(&(fourcc, modifier)) = self.table.get(index) else {
                        continue;
                    };
                    let known = self.formats.modifiers.entry(fourcc).or_default();
                    if !known.contains(&modifier) {
                        known.push(modifier);
                    }
                }
            }
            Event::Done => return Some(std::mem::take(&mut self.formats)),
            _ => {}
        }
        None
    }
}

fn read_table(file: OwnedFd, len: usize) -> Vec<(u32, u64)> {
    let mut bytes = vec![0; len];
    if let Err(error) = File::from(file).read_exact_at(&mut bytes, 0) {
        tracing::warn!(%error, "failed to read format table");
        return Vec::new();
    }
    let entries = bytes.chunks_exact(ENTRY_LEN);
    entries
        .filter_map(|entry| {
            let fourcc = u32::from_ne_bytes(*entry.first_chunk()?);
            let modifier = u64::from_ne_bytes(*entry.last_chunk()?);
            Some((fourcc, modifier))
        })
        .collect()
}

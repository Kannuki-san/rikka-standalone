use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::Arc;
use std::time::Duration;

use rikka_fs::ReadAt;
use rikka_net::{CancelToken, Client, Error, Result, StatusCode, blocking, header};
use rikka_sync::Mutex;

use crate::release::Release;

const CONNECT_LIMIT: Duration = Duration::from_secs(15);
const SILENCE_LIMIT: Duration = Duration::from_secs(30);
const ATTEMPTS: usize = 4;
const BLOCK_LEN: usize = 4 << 20;
const KEPT_BLOCKS: usize = 4;

#[derive(Debug)]
struct Sources {
    addresses: Vec<String>,
    current: usize,
    directory: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Remote {
    client: blocking::Client,
    len: u64,
    index: String,
    sources: Mutex<Sources>,
    blocks: Mutex<VecDeque<(u64, Arc<[u8]>)>>,
    cancel: CancelToken,
}

fn is_broken_off(error: &Error) -> bool {
    matches!(
        error,
        Error::Body(_) | Error::Transport(_) | Error::ConnectionClosed | Error::Timeout
    )
}

fn whole_len(range: &str) -> Option<u64> {
    range.rsplit_once('/')?.1.parse().ok()
}

impl Remote {
    pub(crate) fn new(release: &Release, cancel: CancelToken) -> Result<Self> {
        let client = Client::builder()
            .connect_timeout(CONNECT_LIMIT)
            .read_timeout(SILENCE_LIMIT)
            .build()?;
        Ok(Self {
            client: client.blocking(),
            len: release.len,
            index: release.index.clone(),
            sources: Mutex::new(Sources {
                addresses: release.sources.clone(),
                current: 0,
                directory: release.directory.clone(),
            }),
            blocks: Mutex::default(),
            cancel,
        })
    }

    fn fetch(&self, address: &str, buffer: &mut [u8], offset: u64) -> Result<()> {
        let range = format!("bytes={offset}-{}", offset + buffer.len() as u64 - 1);
        let answer = self
            .client
            .get(address)
            .header(header::RANGE, range)
            .cancel_token(self.cancel.clone())
            .send()?
            .error_for_status()?;
        let len = answer
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|range| whole_len(range.to_str().ok()?));
        if answer.status() != StatusCode::PARTIAL_CONTENT || len != Some(self.len) {
            return Err(Error::Protocol("the server has another file".to_owned()));
        }
        let piece = answer.bytes_limited(buffer.len())?;
        if piece.len() != buffer.len() {
            return Err(Error::ConnectionClosed);
        }
        buffer.copy_from_slice(&piece);
        Ok(())
    }

    fn source(&self) -> Option<(usize, String)> {
        let mut sources = self.sources.lock();
        if sources.current == sources.addresses.len() {
            let directory = sources.directory.take()?;
            match self.moved(&directory) {
                Ok(moved) => sources.addresses.extend(moved),
                Err(error) => tracing::warn!(%error, "failed to ask for other addresses"),
            }
        }
        let current = sources.current;
        let address = sources.addresses.get(current)?;
        Some((current, address.clone()))
    }

    fn moved(&self, directory: &str) -> Result<Vec<String>> {
        let answer = self
            .client
            .get(directory)
            .cancel_token(self.cancel.clone())
            .send()?
            .error_for_status()?;
        let mut releases: HashMap<String, Vec<String>> = answer.json()?;
        Ok(releases.remove(&self.index).unwrap_or_default())
    }

    fn leave(&self, place: usize) {
        let mut sources = self.sources.lock();
        if sources.current == place {
            sources.current += 1;
        }
    }
}

impl Remote {
    fn download(&self, buffer: &mut [u8], offset: u64) -> io::Result<()> {
        let mut last = Error::Protocol("nobody has the file".to_owned());
        while let Some((place, address)) = self.source() {
            for _ in 0..ATTEMPTS {
                match self.fetch(&address, buffer, offset) {
                    Ok(()) => return Ok(()),
                    Err(error) => last = error,
                }
                if self.cancel.is_cancelled() {
                    return Err(io::Error::other(Error::Cancelled));
                }
                if !is_broken_off(&last) {
                    break;
                }
            }
            tracing::warn!(address, error = %last, "left address");
            self.leave(place);
        }
        Err(io::Error::other(last))
    }

    fn block(&self, number: u64) -> io::Result<Arc<[u8]>> {
        let known = |blocks: &VecDeque<(u64, Arc<[u8]>)>| {
            let found = blocks.iter().find(|(known, _)| *known == number);
            found.map(|(_, block)| block.clone())
        };
        if let Some(block) = known(&self.blocks.lock()) {
            return Ok(block);
        }
        let start = number * BLOCK_LEN as u64;
        let len = self.len.saturating_sub(start).min(BLOCK_LEN as u64);
        if len == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut bytes = vec![0; len as usize];
        self.download(&mut bytes, start)?;
        let block: Arc<[u8]> = bytes.into();
        let mut blocks = self.blocks.lock();
        blocks.truncate(KEPT_BLOCKS - 1);
        blocks.push_front((number, block.clone()));
        Ok(block)
    }
}

impl ReadAt for Remote {
    fn read_exact_at(&self, buffer: &mut [u8], offset: u64) -> io::Result<()> {
        if buffer.len() >= BLOCK_LEN {
            return self.download(buffer, offset);
        }
        let mut done = 0;
        while done < buffer.len() {
            let at = offset + done as u64;
            let block = self.block(at / BLOCK_LEN as u64)?;
            let within = (at % BLOCK_LEN as u64) as usize;
            let rest = block
                .get(within..)
                .filter(|rest| !rest.is_empty())
                .ok_or(io::ErrorKind::UnexpectedEof)?;
            let len = rest.len().min(buffer.len() - done);
            buffer[done..done + len].copy_from_slice(&rest[..len]);
            done += len;
        }
        Ok(())
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.len)
    }
}

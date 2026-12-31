use std::cell::Cell;
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};
use std::rc::Rc;

trait Source: Read + Seek {}

impl<T: Read + Seek> Source for T {}

/// The bytes of an archive, of which its headers get only so many.
pub struct TarStream<'a> {
    data: Data<'a>,
    readable: Rc<Cell<u64>>,
}

enum Data<'a> {
    Stored {
        source: &'a mut dyn Source,
        length: u64,
    },
    Decoded {
        decoder: Box<dyn Read + 'a>,
        position: u64,
    },
}

impl<'a> TarStream<'a> {
    pub(crate) fn stored(
        source: &'a mut (impl Read + Seek),
        readable: Rc<Cell<u64>>,
    ) -> io::Result<TarStream<'a>> {
        let length = source.seek(SeekFrom::End(0))?;
        source.rewind()?;
        Ok(TarStream {
            data: Data::Stored { source, length },
            readable,
        })
    }

    pub(crate) fn decoded(decoder: impl Read + 'a, readable: Rc<Cell<u64>>) -> TarStream<'a> {
        TarStream {
            data: Data::Decoded {
                decoder: Box::new(decoder),
                position: 0,
            },
            readable,
        }
    }
}

impl fmt::Debug for TarStream<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("TarStream").finish_non_exhaustive()
    }
}

impl Read for TarStream<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let readable = self.readable.get();
        if readable == 0 && !buffer.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the headers of a tar member are too long",
            ));
        }
        let most = usize::try_from(readable).map_or(buffer.len(), |most| most.min(buffer.len()));
        let count = match &mut self.data {
            Data::Stored { source, .. } => source.read(&mut buffer[..most])?,
            Data::Decoded { decoder, position } => {
                let count = decoder.read(&mut buffer[..most])?;
                *position += count as u64;
                count
            }
        };
        self.readable.set(readable - count as u64);
        Ok(count)
    }
}

impl Seek for TarStream<'_> {
    fn seek(&mut self, target: SeekFrom) -> io::Result<u64> {
        match (&mut self.data, target) {
            (Data::Stored { source, length }, _) => {
                let position = source.seek(target)?;
                if position > *length {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                Ok(position)
            }
            (Data::Decoded { decoder, position }, SeekFrom::Current(ahead)) => {
                let ahead = u64::try_from(ahead).map_err(|_| io::ErrorKind::Unsupported)?;
                let skipped = io::copy(&mut decoder.take(ahead), &mut io::sink())?;
                if skipped < ahead {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                *position += skipped;
                Ok(*position)
            }
            (Data::Decoded { .. }, _) => Err(io::ErrorKind::Unsupported.into()),
        }
    }
}

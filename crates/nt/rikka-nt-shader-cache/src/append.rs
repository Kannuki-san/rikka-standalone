use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};

pub(crate) fn append(file: &mut File, record: &[u8]) -> io::Result<()> {
    let end = file.stream_position()?;
    if let Err(error) = file.write_all(record) {
        file.set_len(end)?;
        file.seek(SeekFrom::Start(end))?;
        return Err(error);
    }
    Ok(())
}

pub(crate) fn rewrite(file: &mut File, bytes: &[u8]) -> io::Result<()> {
    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(bytes)
}

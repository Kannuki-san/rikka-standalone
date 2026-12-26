use std::cmp::Ordering;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::time::Duration;

const WINDOW: usize = 1024;

fn folded(name: &[u8]) -> impl Iterator<Item = u8> {
    name.iter().map(u8::to_ascii_lowercase)
}

#[derive(Debug)]
pub(crate) struct Index {
    names: File,
    len: u64,
}

impl Index {
    pub(crate) fn of(folder: &Path, kept_in: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(folder)?;
        let name = format!(
            "{:x}-{:x}-{:x}.{:x}",
            metadata.dev(),
            metadata.ino(),
            metadata.mtime(),
            metadata.mtime_nsec()
        );
        let path = kept_in.join(name);
        let names = match File::open(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                make(folder, kept_in, &path)?;
                File::open(&path)?
            }
            opened => opened?,
        };
        Ok(Self {
            len: names.metadata()?.len(),
            names,
        })
    }

    pub(crate) fn starting_with(&self, prefix: &str) -> io::Result<Vec<String>> {
        let order = |line: &[u8]| {
            let start = &line[..line.len().min(prefix.len())];
            folded(start).cmp(folded(prefix.as_bytes()))
        };
        let (mut low, mut high) = (0, self.len);
        while low < high {
            let middle = low.midpoint(high);
            match self.line_after(middle)? {
                Some((start, line)) if start < high => {
                    if order(&line) == Ordering::Less {
                        low = start + line.len() as u64 + 1;
                    } else {
                        high = middle;
                    }
                }
                _ => high = middle,
            }
        }
        let mut found = Vec::new();
        while let Some((start, line)) = self.line_at(low)?
            && order(&line) == Ordering::Equal
        {
            low = start + line.len() as u64 + 1;
            found.push(String::from_utf8_lossy(&line).into_owned());
        }
        Ok(found)
    }

    fn line_after(&self, place: u64) -> io::Result<Option<(u64, Vec<u8>)>> {
        if place == 0 {
            return self.line_at(0);
        }
        let mut window = [0; WINDOW];
        let len = self.names.read_at(&mut window, place - 1)?;
        let end = window[..len].iter().position(|byte| *byte == b'\n');
        end.map_or(Ok(None), |end| self.line_at(place + end as u64))
    }

    fn line_at(&self, start: u64) -> io::Result<Option<(u64, Vec<u8>)>> {
        let mut window = [0; WINDOW];
        let len = self.names.read_at(&mut window, start)?;
        let end = window[..len].iter().position(|byte| *byte == b'\n');
        Ok(end.map(|end| (start, window[..end].to_vec())))
    }
}

fn make(folder: &Path, kept_in: &Path, path: &Path) -> io::Result<()> {
    const KEPT: Duration = Duration::from_hours(30 * 24);
    let mut names: Vec<_> = fs::read_dir(folder)?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.contains('\n'))
        .collect();
    names.sort_by_cached_key(|name| name.to_ascii_lowercase());
    let contents: String = names.iter().flat_map(|name| [name, "\n"]).collect();
    fs::create_dir_all(kept_in)?;
    let fresh = path.with_added_extension(std::process::id().to_string());
    fs::write(&fresh, contents)?;
    fs::rename(fresh, path)?;
    for entry in fs::read_dir(kept_in)?.flatten() {
        let used = entry.metadata().and_then(|data| data.accessed());
        if used.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEPT)) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

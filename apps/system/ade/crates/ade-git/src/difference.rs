use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const REGULAR: &[u8] = b"100644";
const EXECUTABLE: &[u8] = b"100755";
const ABSENT: &[u8] = b"000000";

/// The contents of a file at one moment, by the name git gives them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob {
    oid: String,
    executable: bool,
}

impl Blob {
    #[must_use]
    pub fn oid(&self) -> &str {
        &self.oid
    }

    #[must_use]
    pub fn is_executable(&self) -> bool {
        self.executable
    }
}

/// A file whose contents or name changed: `before` is missing for a new one, `after` for a
/// removed one, and `from` names a moved one as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    pub path: PathBuf,
    pub from: Option<PathBuf>,
    pub before: Option<Blob>,
    pub after: Option<Blob>,
}

pub(crate) fn parse(output: &[u8]) -> Vec<Difference> {
    let mut fields = output.split(|byte| *byte == 0);
    let mut differences = Vec::new();
    while let Some(heading) = fields.next() {
        let Some(heading) = heading.strip_prefix(b":") else {
            continue;
        };
        let words: Vec<&[u8]> = heading.split(|byte| *byte == b' ').collect();
        let [old_mode, new_mode, old, new, status] = words[..] else {
            continue;
        };
        let Some(first) = fields.next().map(path_of) else {
            break;
        };
        let (from, path) = match status.first() {
            Some(b'R') => match fields.next().map(path_of) {
                Some(path) => (Some(first), path),
                None => break,
            },
            _ => (None, first),
        };
        let (Side::File(before), Side::File(after)) = (side(old_mode, old), side(new_mode, new))
        else {
            continue;
        };
        let same_contents = match (&before, &after) {
            (Some(before), Some(after)) => before.oid == after.oid,
            _ => false,
        };
        if same_contents && from.is_none() {
            continue;
        }
        differences.push(Difference {
            path,
            from,
            before,
            after,
        });
    }
    differences
}

enum Side {
    File(Option<Blob>),
    Other,
}

fn side(mode: &[u8], oid: &[u8]) -> Side {
    match mode {
        ABSENT => Side::File(None),
        REGULAR | EXECUTABLE => Side::File(Some(Blob {
            oid: String::from_utf8_lossy(oid).into_owned(),
            executable: mode == EXECUTABLE,
        })),
        _ => Side::Other,
    }
}

pub(crate) fn path_of(name: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(name))
}

pub(crate) fn drop_brought(differences: &mut Vec<Difference>, brought: Vec<Difference>) {
    let brought: HashMap<PathBuf, Option<Blob>> = brought
        .into_iter()
        .map(|difference| (difference.path, difference.after))
        .collect();
    let gives = |path: &Path, after: Option<&Blob>| {
        brought
            .get(path)
            .is_some_and(|given| given.as_ref().map(Blob::oid) == after.map(Blob::oid))
    };
    differences.retain(|difference| {
        let is_brought = gives(&difference.path, difference.after.as_ref())
            && difference
                .from
                .as_deref()
                .is_none_or(|from| gives(from, None));
        !is_brought
    });
}

pub(crate) fn batch(mut output: &[u8]) -> Option<HashMap<String, Vec<u8>>> {
    let mut contents = HashMap::new();
    while !output.is_empty() {
        let end = output.iter().position(|byte| *byte == b'\n')?;
        let heading = std::str::from_utf8(&output[..end]).ok()?;
        let mut words = heading.split(' ');
        let (oid, _kind, size) = (words.next()?, words.next()?, words.next()?);
        let size: usize = size.parse().ok()?;
        let body = output.get(end + 1..end + 1 + size)?;
        contents.insert(oid.to_owned(), body.to_vec());
        output = output.get(end + size + 2..)?;
    }
    Some(contents)
}

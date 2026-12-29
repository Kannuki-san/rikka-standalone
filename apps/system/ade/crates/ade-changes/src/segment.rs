use std::path::PathBuf;

use ade_git::{Blob, Difference};

#[derive(Clone, Debug)]
pub(crate) struct Segment {
    pub(crate) from: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) before: Option<Blob>,
    pub(crate) after: Option<Blob>,
}

impl Segment {
    fn new(difference: Difference) -> Segment {
        Segment {
            from: difference.from.unwrap_or_else(|| difference.path.clone()),
            path: difference.path,
            before: difference.before,
            after: difference.after,
        }
    }

    fn is_undone(&self) -> bool {
        self.from == self.path && holds_same(self.before.as_ref(), self.after.as_ref())
    }
}

fn holds_same(one: Option<&Blob>, other: Option<&Blob>) -> bool {
    one.map(Blob::oid) == other.map(Blob::oid)
}

pub(crate) fn extend(segments: &mut Vec<Segment>, difference: Difference) {
    let next = Segment::new(difference);
    let continued = segments
        .iter()
        .rposition(|segment| segment.path == next.from)
        .filter(|at| holds_same(segments[*at].after.as_ref(), next.before.as_ref()));
    let Some(at) = continued else {
        segments.push(next);
        return;
    };
    let segment = &mut segments[at];
    segment.after = next.after;
    match segment.before {
        Some(_) => segment.path = next.path,
        None => {
            segment.from = next.path.clone();
            segment.path = next.path;
        }
    }
    if segment.is_undone() {
        segments.remove(at);
    }
}

use std::ops::Range;

use rikka_text_unicode::{graphemes, nfkc};

pub(crate) fn folded(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    nfkc(text).chars().flat_map(char::to_lowercase).collect()
}

pub(crate) fn source_at(source: &str, folded_at: usize) -> usize {
    if source.is_ascii() {
        return folded_at;
    }
    let mut passed = 0;
    for (at, cluster) in graphemes(source) {
        passed += match cluster.is_ascii() {
            true => cluster.len(),
            false => folded(cluster).len(),
        };
        if passed > folded_at {
            return at;
        }
    }
    source.len()
}

struct Seam {
    folded: usize,
    source: usize,
}

pub(crate) struct Folding {
    text: String,
    seams: Vec<Seam>,
    source_len: usize,
}

impl Folding {
    pub(crate) fn of(source: &str) -> Folding {
        let source_len = source.len();
        if source.is_ascii() {
            return Folding {
                text: folded(source),
                seams: Vec::new(),
                source_len,
            };
        }
        let mut text = String::with_capacity(source_len);
        let mut seams = Vec::new();
        for (at, cluster) in graphemes(source) {
            seams.push(Seam {
                folded: text.len(),
                source: at,
            });
            text.push_str(&folded(cluster));
        }
        Folding {
            text,
            seams,
            source_len,
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn source(&self, range: Range<usize>) -> Range<usize> {
        if self.seams.is_empty() {
            return range;
        }
        let first = self
            .seams
            .partition_point(|seam| seam.folded <= range.start)
            .saturating_sub(1);
        let after = self.seams.partition_point(|seam| seam.folded < range.end);
        let end = self
            .seams
            .get(after)
            .map_or(self.source_len, |seam| seam.source);
        self.seams[first].source..end
    }
}

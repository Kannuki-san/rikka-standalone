use rikka_fuzzy::{Needle, ranked};

/// The rows whose title matches `query`, best first; a blank query keeps every row in order.
#[must_use]
pub fn matching<'a>(titles: impl IntoIterator<Item = &'a str>, query: &str) -> Vec<usize> {
    let needle = Needle::new(query);
    let scored = titles
        .into_iter()
        .enumerate()
        .filter_map(|(row, title)| Some((needle.score(title)?, row)));
    ranked(scored).into_iter().map(|(_, row)| row).collect()
}

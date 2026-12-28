use std::borrow::Cow;

#[must_use]
pub fn truncate(text: &str, max_chars: usize) -> Cow<'_, str> {
    if text.chars().count() <= max_chars {
        return Cow::Borrowed(text);
    }
    Cow::Owned(text.chars().take(max_chars).chain(['…']).collect())
}

/// `text` cut to its last `max_chars`, for paths and other text whose end says the most.
#[must_use]
pub fn truncate_start(text: &str, max_chars: usize) -> Cow<'_, str> {
    let cut = text.chars().count().saturating_sub(max_chars);
    if cut == 0 {
        return Cow::Borrowed(text);
    }
    Cow::Owned(['…'].into_iter().chain(text.chars().skip(cut)).collect())
}

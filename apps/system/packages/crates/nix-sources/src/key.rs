const KEY_LENGTH: usize = 44;

pub(crate) fn is_public_key(word: &str) -> bool {
    let Some((name, key)) = word.rsplit_once(':') else {
        return false;
    };
    let named = !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
    let encoded = key.len() == KEY_LENGTH
        && key.ends_with('=')
        && key[..KEY_LENGTH - 1]
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '/'));
    named && encoded
}

pub(crate) fn host_of(key: &str) -> &str {
    let name = key.rsplit_once(':').map_or(key, |(name, _)| name);
    match name.rsplit_once('-') {
        Some((host, version)) if version.chars().all(|ch| ch.is_ascii_digit()) => host,
        _ => name,
    }
}

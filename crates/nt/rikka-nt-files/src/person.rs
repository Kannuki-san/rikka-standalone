const DEFAULT_NAME: &str = "Rikka";
const NAME_LIMIT: usize = 20;
const FORBIDDEN: &str = "\"/\\[]:;|=,+*?<>";

/// What Windows calls the person: their name on Linux, as far as it allows it.
pub fn person_name() -> String {
    let name = std::env::var("USER").unwrap_or_default();
    let name = name
        .chars()
        .filter(|letter| !letter.is_control() && !FORBIDDEN.contains(*letter))
        .take(NAME_LIMIT)
        .collect::<String>();
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() {
        DEFAULT_NAME.to_owned()
    } else {
        name.to_owned()
    }
}

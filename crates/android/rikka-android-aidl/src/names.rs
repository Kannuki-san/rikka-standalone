const KEYWORDS: [&str; 38] = [
    "as", "async", "await", "box", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "final", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "override", "priv", "pub", "ref", "return", "static", "struct", "trait", "try", "type",
    "unsafe", "use", "where", "while",
];

pub(crate) fn snake(name: &str) -> String {
    let letters: Vec<char> = name.chars().collect();
    let mut snake = String::new();
    for (index, letter) in letters.iter().enumerate() {
        let is_start = letter.is_uppercase()
            && index > 0
            && letters[index - 1] != '_'
            && (!letters[index - 1].is_uppercase()
                || letters
                    .get(index + 1)
                    .is_some_and(|next| next.is_lowercase()));
        if is_start {
            snake.push('_');
        }
        snake.extend(letter.to_lowercase());
    }
    escaped(&snake)
}

pub(crate) fn upper(name: &str) -> String {
    if name.chars().any(char::is_lowercase) {
        snake(name).trim_start_matches("r#").to_uppercase()
    } else {
        name.to_owned()
    }
}

pub(crate) fn pascal(name: &str) -> String {
    name.split('_')
        .flat_map(|part| {
            let mut letters = part.chars();
            let first = letters.next().map(|first| first.to_ascii_uppercase());
            first.into_iter().chain(letters)
        })
        .collect()
}

pub(crate) fn escaped(name: &str) -> String {
    if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_owned()
    }
}

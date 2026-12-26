/// Splits arguments as programs of Windows do: spaces separate them unless
/// they are quoted, and backslashes count only before a quote.
#[must_use]
pub fn split_arguments(line: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut current: Option<String> = None;
    let mut is_quoted = false;
    let mut backslashes = 0;
    for letter in line.chars() {
        if letter == '\\' {
            backslashes += 1;
            current.get_or_insert_default();
            continue;
        }
        let kept = if letter == '"' {
            backslashes / 2
        } else {
            backslashes
        };
        let is_escaped = letter == '"' && backslashes % 2 == 1;
        if backslashes > 0 {
            let argument = current.get_or_insert_default();
            argument.extend(std::iter::repeat_n('\\', kept));
            backslashes = 0;
        }
        match letter {
            '"' if !is_escaped => {
                is_quoted = !is_quoted;
                current.get_or_insert_default();
            }
            ' ' | '\t' if !is_quoted => arguments.extend(current.take()),
            letter => current.get_or_insert_default().push(letter),
        }
    }
    if backslashes > 0 {
        let argument = current.get_or_insert_default();
        argument.extend(std::iter::repeat_n('\\', backslashes));
    }
    arguments.extend(current);
    arguments
}

/// Splits a command into the program and the rest. A path with spaces need not
/// be quoted, as long as it ends as those of programs do.
#[must_use]
pub fn split_command(command: &str) -> (String, String) {
    const ENDINGS: [&str; 5] = [".exe", ".com", ".bat", ".cmd", ".msi"];
    let command = command.trim();
    if let Some(quoted) = command.strip_prefix('"') {
        let (program, rest) = quoted.split_once('"').unwrap_or((quoted, ""));
        return (program.to_owned(), rest.trim_start().to_owned());
    }
    let lowered = command.to_ascii_lowercase();
    let end = ENDINGS
        .iter()
        .flat_map(|ending| {
            let found = lowered.match_indices(ending);
            found.map(|(at, _)| at + ending.len())
        })
        .filter(|end| {
            lowered[*end..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
        })
        .min()
        .or_else(|| command.find(char::is_whitespace))
        .unwrap_or(command.len());
    let (program, rest) = command.split_at(end);
    (program.to_owned(), rest.trim_start().to_owned())
}

use crate::error::{Error, Result};
use crate::link::IconLocation;

const SECTION: &str = "InternetShortcut";

/// A shortcut to an address: a `.url` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InternetShortcut {
    pub address: String,
    pub working_dir: Option<String>,
    pub icon: Option<IconLocation>,
}

fn section_name(line: &str) -> Option<&str> {
    let (name, _) = line.strip_prefix('[')?.split_once(']')?;
    Some(name.trim())
}

fn unquoted(value: &str) -> &str {
    let value = value.trim();
    ['"', '\'']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(value)
}

impl InternetShortcut {
    pub fn parse(data: &[u8]) -> Result<InternetShortcut> {
        let text = rikka_encoding::decode(data).text;
        let is_own =
            |line: &str| section_name(line).is_some_and(|name| name.eq_ignore_ascii_case(SECTION));
        let values: Vec<(&str, &str)> = text
            .lines()
            .map(str::trim)
            .skip_while(|line| !is_own(line))
            .skip(1)
            .take_while(|line| section_name(line).is_none())
            .filter_map(|line| line.split_once('='))
            .collect();
        let value = |wanted: &str| {
            let (_, value) = values
                .iter()
                .find(|(name, _)| name.trim().eq_ignore_ascii_case(wanted))?;
            Some(unquoted(value)).filter(|value| !value.is_empty())
        };
        let index = value("IconIndex").and_then(|index| index.parse().ok());
        Ok(InternetShortcut {
            address: value("URL").ok_or(Error::Foreign)?.to_owned(),
            working_dir: value("WorkingDirectory").map(str::to_owned),
            icon: value("IconFile").map(|path| IconLocation {
                path: path.to_owned(),
                index: index.unwrap_or_default(),
            }),
        })
    }
}

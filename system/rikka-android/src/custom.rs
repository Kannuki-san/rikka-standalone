use std::fs;
use std::path::Path;

use rikka_types::LocaleCategory;

const LOCAL_TIME: &str = "/etc/localtime";
const ZONES: &str = "zoneinfo";
const USUAL_LANGUAGE: &str = "en-US";

/// What is customary where the person is.
#[derive(Clone, Debug)]
pub(crate) struct Custom {
    pub(crate) time_zone: Option<String>,
    pub(crate) languages: Vec<String>,
}

impl Custom {
    pub(crate) fn of_person() -> Self {
        let locale = LocaleCategory::Messages.locale();
        let language = locale
            .map(|locale| locale.tag())
            .filter(|tag| tag.len() > 1);
        Self {
            time_zone: time_zone(),
            languages: vec![language.unwrap_or_else(|| USUAL_LANGUAGE.to_owned())],
        }
    }
}

/// The name of the time zone, which is that of the file the clock follows.
fn time_zone() -> Option<String> {
    let mut path = Path::new(LOCAL_TIME).to_owned();
    while let Ok(target) = fs::read_link(&path) {
        path = path.parent()?.join(target);
        let parts: Vec<_> = path.iter().collect();
        if let Some(at) = parts.iter().rposition(|part| *part == ZONES) {
            let name = parts[at + 1..].iter().collect::<std::path::PathBuf>();
            return name.to_str().map(str::to_owned);
        }
    }
    None
}

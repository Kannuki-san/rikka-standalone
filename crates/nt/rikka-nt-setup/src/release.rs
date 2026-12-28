use rikka_i18n::Locale;
use serde::Deserialize;

const RELEASES: &str = include_str!("../data/releases.json");
const DIRECTORY: &str = "https://rikka.sh/windows/releases.json";
const FALLBACK: &str = "en-US";

/// A Windows people can download from Microsoft, which the kernel is known to
/// run.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Release {
    /// The tag of its language, such as `ja-JP`.
    pub language: String,
    /// How long the file is, most of which nobody has to download.
    pub len: u64,
    /// The digest of its table of contents, which in turn has the digests of
    /// all that is in it. Whoever sends the file cannot change any of it.
    pub index: String,
    /// Addresses of the file, the best first.
    pub sources: Vec<String>,
    /// The address of a list with more of them, should none of these work.
    #[serde(skip)]
    pub directory: Option<String>,
}

impl Release {
    /// The one that comes closest to a language and its region, or else the one
    /// in English.
    #[must_use]
    pub fn in_language(tag: &str) -> Self {
        let wanted: Locale = tag.parse().unwrap_or_default();
        let mut releases: Vec<Self> =
            serde_json::from_str(RELEASES).expect("the list of releases is one");
        let place_of = |language: &str| {
            releases
                .iter()
                .position(|release| release.language == language)
        };
        let place = place_of(&wanted.to_string())
            .or_else(|| place_of(closest(&wanted)?))
            .or_else(|| place_of(FALLBACK))
            .expect("there is a release in English");
        Self {
            directory: Some(DIRECTORY.to_owned()),
            ..releases.swap_remove(place)
        }
    }
}

fn closest(wanted: &Locale) -> Option<&'static str> {
    let is_traditional = wanted.script() == Some("Hant")
        || matches!(wanted.region(), Some("TW" | "HK" | "MO")) && wanted.script() != Some("Hans");
    Some(match (wanted.language(), wanted.region()) {
        ("ar", _) => "ar-SA",
        ("bg", _) => "bg-BG",
        ("cs", _) => "cs-CZ",
        ("da", _) => "da-DK",
        ("de", _) => "de-DE",
        ("el", _) => "el-GR",
        ("en", None) => "en-US",
        ("en", _) => "en-GB",
        ("es", None) => "es-ES",
        ("es", _) => "es-MX",
        ("et", _) => "et-EE",
        ("fi", _) => "fi-FI",
        ("fr", _) => "fr-FR",
        ("he", _) => "he-IL",
        ("hr", _) => "hr-HR",
        ("hu", _) => "hu-HU",
        ("it", _) => "it-IT",
        ("ja", _) => "ja-JP",
        ("ko", _) => "ko-KR",
        ("lt", _) => "lt-LT",
        ("lv", _) => "lv-LV",
        ("nb" | "nn" | "no", _) => "nb-NO",
        ("nl", _) => "nl-NL",
        ("pl", _) => "pl-PL",
        ("pt", None) => "pt-BR",
        ("pt", _) => "pt-PT",
        ("ro", _) => "ro-RO",
        ("ru", _) => "ru-RU",
        ("sk", _) => "sk-SK",
        ("sl", _) => "sl-SI",
        ("sr", _) => "sr-Latn-RS",
        ("sv", _) => "sv-SE",
        ("th", _) => "th-TH",
        ("tr", _) => "tr-TR",
        ("uk", _) => "uk-UA",
        ("zh", _) if is_traditional => "zh-TW",
        ("zh", _) => "zh-CN",
        _ => return None,
    })
}

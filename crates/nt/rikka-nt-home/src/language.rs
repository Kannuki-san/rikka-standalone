use serde::{Deserialize, Serialize};

macro_rules! languages {
    ($($variant:ident: $tag:literal, $name:literal, $number:literal, [$ansi:literal, $oem:literal];)*) => {
        /// A language programs of Windows can be in.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum Language {
            $(#[serde(rename = $tag)] $variant,)*
        }

        impl Language {
            pub const ALL: &[Self] = &[$(Self::$variant,)*];

            /// What Windows calls it.
            #[must_use]
            pub fn tag(self) -> &'static str {
                match self {
                    $(Self::$variant => $tag,)*
                }
            }

            /// What those who speak it call it.
            #[must_use]
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            /// Its number, as `LCID`.
            #[must_use]
            pub fn number(self) -> u16 {
                match self {
                    $(Self::$variant => $number,)*
                }
            }

            /// The code pages of texts that are not Unicode, in windows and in
            /// consoles.
            #[must_use]
            pub fn code_pages(self) -> [u16; 2] {
                match self {
                    $(Self::$variant => [$ansi, $oem],)*
                }
            }
        }
    };
}

languages! {
    Bulgarian: "bg-BG", "български", 0x0402, [1251, 866];
    Czech: "cs-CZ", "čeština", 0x0405, [1250, 852];
    Danish: "da-DK", "dansk", 0x0406, [1252, 850];
    German: "de-DE", "Deutsch", 0x0407, [1252, 850];
    Estonian: "et-EE", "eesti", 0x0425, [1257, 775];
    AmericanEnglish: "en-US", "English (United States)", 0x0409, [1252, 437];
    BritishEnglish: "en-GB", "English (United Kingdom)", 0x0809, [1252, 850];
    Spanish: "es-ES", "español (España)", 0x0c0a, [1252, 850];
    MexicanSpanish: "es-MX", "español (México)", 0x080a, [1252, 850];
    French: "fr-FR", "français (France)", 0x040c, [1252, 850];
    CanadianFrench: "fr-CA", "français (Canada)", 0x0c0c, [1252, 850];
    Croatian: "hr-HR", "hrvatski", 0x041a, [1250, 852];
    Italian: "it-IT", "italiano", 0x0410, [1252, 850];
    Latvian: "lv-LV", "latviešu", 0x0426, [1257, 775];
    Lithuanian: "lt-LT", "lietuvių", 0x0427, [1257, 775];
    Hungarian: "hu-HU", "magyar", 0x040e, [1250, 852];
    Dutch: "nl-NL", "Nederlands", 0x0413, [1252, 850];
    Norwegian: "nb-NO", "norsk bokmål", 0x0414, [1252, 850];
    Polish: "pl-PL", "polski", 0x0415, [1250, 852];
    BrazilianPortuguese: "pt-BR", "português (Brasil)", 0x0416, [1252, 850];
    Portuguese: "pt-PT", "português (Portugal)", 0x0816, [1252, 850];
    Romanian: "ro-RO", "română", 0x0418, [1250, 852];
    Slovak: "sk-SK", "slovenčina", 0x041b, [1250, 852];
    Slovenian: "sl-SI", "slovenščina", 0x0424, [1250, 852];
    Serbian: "sr-Latn-RS", "srpski", 0x241a, [1250, 852];
    Finnish: "fi-FI", "suomi", 0x040b, [1252, 850];
    Swedish: "sv-SE", "svenska", 0x041d, [1252, 850];
    Turkish: "tr-TR", "Türkçe", 0x041f, [1254, 857];
    Greek: "el-GR", "Ελληνικά", 0x0408, [1253, 737];
    Russian: "ru-RU", "русский", 0x0419, [1251, 866];
    Ukrainian: "uk-UA", "українська", 0x0422, [1251, 866];
    Hebrew: "he-IL", "עברית", 0x040d, [1255, 862];
    Arabic: "ar-SA", "العربية", 0x0401, [1256, 720];
    Thai: "th-TH", "ไทย", 0x041e, [874, 874];
    Korean: "ko-KR", "한국어", 0x0412, [949, 949];
    Japanese: "ja-JP", "日本語", 0x0411, [932, 932];
    SimplifiedChinese: "zh-CN", "中文(简体)", 0x0804, [936, 936];
    TraditionalChinese: "zh-TW", "中文(繁體)", 0x0404, [950, 950];
}

impl Language {
    /// The one of a tag, whatever its case.
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        let mut all = Self::ALL.iter().copied();
        all.find(|language| language.tag().eq_ignore_ascii_case(tag))
    }

    /// The one of a number, as `LCID`.
    #[must_use]
    pub fn from_number(number: u16) -> Option<Self> {
        let mut all = Self::ALL.iter().copied();
        all.find(|language| language.number() == number)
    }
}

use jiff::civil::Weekday;
use rikka_types::LocaleCategory;

const SUNDAY_FIRST: &[&str] = &[
    "AG", "AS", "BD", "BR", "BS", "BT", "BW", "BZ", "CA", "CO", "DM", "DO", "ET", "GT", "GU", "HK",
    "HN", "ID", "IL", "IN", "JM", "JP", "KE", "KH", "KR", "LA", "MH", "MM", "MO", "MT", "MX", "MZ",
    "NI", "NP", "PA", "PE", "PH", "PK", "PR", "PT", "PY", "SA", "SG", "SV", "TH", "TT", "TW", "UM",
    "US", "VE", "VI", "WS", "YE", "ZA", "ZW",
];
const SATURDAY_FIRST: &[&str] = &[
    "AE", "AF", "BH", "DJ", "DZ", "EG", "IQ", "IR", "JO", "KW", "LY", "OM", "QA", "SD", "SY",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Week {
    first: Weekday,
    weekend: [Weekday; 2],
}

impl Week {
    #[must_use]
    pub fn local() -> Week {
        Week::of_region(&region().unwrap_or_default())
    }

    #[must_use]
    pub fn of_region(region: &str) -> Week {
        if SATURDAY_FIRST.contains(&region) {
            return Week {
                first: Weekday::Saturday,
                weekend: [Weekday::Friday, Weekday::Saturday],
            };
        }
        Week {
            first: match SUNDAY_FIRST.contains(&region) {
                true => Weekday::Sunday,
                false => Weekday::Monday,
            },
            weekend: [Weekday::Saturday, Weekday::Sunday],
        }
    }

    #[must_use]
    pub fn starting(self, first: Weekday) -> Week {
        Week { first, ..self }
    }

    #[must_use]
    pub fn first(self) -> Weekday {
        self.first
    }

    #[must_use]
    pub fn days(self) -> [Weekday; 7] {
        std::array::from_fn(|step| self.first.wrapping_add(step as i64))
    }

    #[must_use]
    pub fn rests(self, day: Weekday) -> bool {
        self.weekend.contains(&day)
    }
}

fn region() -> Option<String> {
    LocaleCategory::Time
        .locale()
        .and_then(|locale| locale.territory().map(str::to_ascii_uppercase))
        .or_else(|| {
            rikka_i18n::current_locale()
                .region()
                .map(str::to_ascii_uppercase)
        })
}

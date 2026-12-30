use serde::{Deserialize, Serialize};

/// The terms a model or an outfit may be used under.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct License {
    /// Empty when nobody states one.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// What the terms allow. Unknown when absent, which is no permission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Permissions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copyright: Option<String>,
    /// How to reach whoever grants the license.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contact: Option<String>,
    /// Licenses of what others made and this contains.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub third_party: Option<String>,
    /// Where terms beyond the license are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub further_url: Option<String>,
    /// Terms in the words of the author.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<String>,
}

/// What may be done with a figure that is worn as an avatar, in the categories of VRM 1.0. The
/// default allows the least.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub worn_by: Wearers,
    pub commercial: CommercialUse,
    pub credit: Credit,
    pub changes: Alteration,
    /// Handing the unchanged model on.
    pub redistribution: bool,
    pub violence: bool,
    pub sexual_content: bool,
    pub politics_and_religion: bool,
    pub hate: bool,
}

/// Who may appear as the figure, the fewest first.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Wearers {
    #[default]
    Author,
    /// Those the author allowed it to one by one.
    Licensed,
    Everyone,
}

/// Who may earn money with it, the fewest first.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum CommercialUse {
    #[default]
    Nobody,
    Individuals,
    Everyone,
}

/// Whether the author has to be named.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Credit {
    #[default]
    Required,
    Unnecessary,
}

/// What may become of a changed version, the least first.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Alteration {
    #[default]
    Forbidden,
    /// Changes stay with whoever makes them.
    Private,
    Redistributable,
}

impl Permissions {
    /// What both allow.
    #[must_use]
    pub fn and(self, other: Permissions) -> Permissions {
        Permissions {
            worn_by: self.worn_by.min(other.worn_by),
            commercial: self.commercial.min(other.commercial),
            credit: self.credit.min(other.credit),
            changes: self.changes.min(other.changes),
            redistribution: self.redistribution && other.redistribution,
            violence: self.violence && other.violence,
            sexual_content: self.sexual_content && other.sexual_content,
            politics_and_religion: self.politics_and_religion && other.politics_and_religion,
            hate: self.hate && other.hate,
        }
    }
}

struct Known {
    name: &'static str,
    url: &'static str,
    commercial: CommercialUse,
    credit: Credit,
    changes: Alteration,
}

const fn attribution(
    name: &'static str,
    url: &'static str,
    commercial: CommercialUse,
    changes: Alteration,
) -> Known {
    Known {
        name,
        url,
        commercial,
        credit: Credit::Required,
        changes,
    }
}

const CREATIVE_COMMONS: [Known; 7] = [
    Known {
        name: "CC0 1.0",
        url: "https://creativecommons.org/publicdomain/zero/1.0/",
        commercial: CommercialUse::Everyone,
        credit: Credit::Unnecessary,
        changes: Alteration::Redistributable,
    },
    attribution(
        "CC BY 4.0",
        "https://creativecommons.org/licenses/by/4.0/",
        CommercialUse::Everyone,
        Alteration::Redistributable,
    ),
    attribution(
        "CC BY-SA 4.0",
        "https://creativecommons.org/licenses/by-sa/4.0/",
        CommercialUse::Everyone,
        Alteration::Redistributable,
    ),
    attribution(
        "CC BY-NC 4.0",
        "https://creativecommons.org/licenses/by-nc/4.0/",
        CommercialUse::Nobody,
        Alteration::Redistributable,
    ),
    attribution(
        "CC BY-NC-SA 4.0",
        "https://creativecommons.org/licenses/by-nc-sa/4.0/",
        CommercialUse::Nobody,
        Alteration::Redistributable,
    ),
    attribution(
        "CC BY-ND 4.0",
        "https://creativecommons.org/licenses/by-nd/4.0/",
        CommercialUse::Everyone,
        Alteration::Private,
    ),
    attribution(
        "CC BY-NC-ND 4.0",
        "https://creativecommons.org/licenses/by-nc-nd/4.0/",
        CommercialUse::Nobody,
        Alteration::Private,
    ),
];

impl License {
    /// What to call it: its name, or else its address.
    #[must_use]
    pub fn title(&self) -> &str {
        match (self.name.is_empty(), &self.url) {
            (false, _) => &self.name,
            (true, Some(url)) => url,
            (true, None) if *self == License::default() => "unknown terms",
            (true, None) => "terms of its own",
        }
    }

    /// A license by its name alone. What it allows is only known of Creative Commons licenses,
    /// which are recognized by their name, their SPDX identifier or their address.
    #[must_use]
    pub fn named(name: &str) -> License {
        let name = name.trim();
        let plain = |text: &str| text.replace('-', " ").to_ascii_uppercase();
        let wanted = plain(name);
        let known = CREATIVE_COMMONS
            .iter()
            .find(|known| plain(known.name) == wanted || known.url == name);
        match known {
            Some(known) => License {
                name: known.name.to_owned(),
                url: Some(known.url.to_owned()),
                permissions: Some(Permissions {
                    worn_by: Wearers::Everyone,
                    commercial: known.commercial,
                    credit: known.credit,
                    changes: known.changes,
                    redistribution: true,
                    violence: true,
                    sexual_content: true,
                    politics_and_religion: true,
                    hate: true,
                }),
                ..License::default()
            },
            None => License {
                name: name.to_owned(),
                ..License::default()
            },
        }
    }
}

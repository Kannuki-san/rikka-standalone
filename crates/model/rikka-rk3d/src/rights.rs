use std::collections::BTreeSet;

use rikka_model_core::Extension;
use serde::{Deserialize, Serialize};

use crate::document::{Document, License};
use crate::reference::Owner;
use crate::resolve::Resolved;

/// Who made what is shown and what may be done with all of it together.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rights {
    pub authors: Vec<String>,
    pub license: Option<License>,
}

impl Extension for Rights {
    const NAME: &'static str = "RK3D rights";
}

impl Document {
    /// The license of the body or of an outfit, which is that of the model unless the outfit has
    /// one of its own.
    #[must_use]
    pub fn license_of(&self, owner: &Owner) -> Option<&License> {
        let own = owner.outfit().and_then(|outfit| self.outfits.get(outfit));
        own.and_then(|outfit| outfit.definition.license.as_ref())
            .or(self.info.license.as_ref())
    }

    /// Who made the body or an outfit, as far as it is known.
    #[must_use]
    pub fn authors_of(&self, owner: &Owner) -> &[String] {
        let own = owner.outfit().and_then(|outfit| self.outfits.get(outfit));
        own.map(|outfit| &outfit.definition)
            .filter(|outfit| !outfit.authors.is_empty() || outfit.license.is_some())
            .map_or(&self.info.authors, |outfit| &outfit.authors)
    }

    /// Gathers the authors and the licenses of everything that is shown: the body and every
    /// outfit a part, a material or an image comes from. Only what all of them allow is allowed,
    /// and when one does not say what it allows, nothing is known to be.
    #[must_use]
    pub fn rights(&self, shown: &Resolved) -> Rights {
        let mut owners = BTreeSet::from([Owner::Body]);
        for (part, worn) in &shown.parts {
            owners.insert(part.owner.clone());
            for material in worn.materials.values() {
                owners.extend(material.owner().cloned());
                owners.extend(
                    self.images_of(material)
                        .filter_map(|image| image.owner().cloned()),
                );
            }
        }
        self.rights_of(&owners)
    }

    pub(crate) fn rights_of(&self, owners: &BTreeSet<Owner>) -> Rights {
        let mut authors: Vec<String> = Vec::new();
        for author in owners.iter().flat_map(|owner| self.authors_of(owner)) {
            if !authors.contains(author) {
                authors.push(author.clone());
            }
        }
        let licenses: Vec<Option<&License>> =
            owners.iter().map(|owner| self.license_of(owner)).collect();
        Rights {
            authors,
            license: together(&licenses),
        }
    }
}

fn together(licenses: &[Option<&License>]) -> Option<License> {
    let unknown = License::default();
    let mut stated: Vec<&License> = Vec::new();
    for license in licenses {
        let license = license.unwrap_or(&unknown);
        if !stated.contains(&license) {
            stated.push(license);
        }
    }
    match stated[..] {
        [only] => (*only != unknown).then(|| only.clone()),
        _ => Some(License {
            name: listed(&stated, " + ", |license| Some(license.title().to_owned()))
                .unwrap_or_default(),
            url: None,
            permissions: stated
                .iter()
                .map(|license| license.permissions)
                .reduce(|one, other| Some(one?.and(other?)))
                .flatten(),
            copyright: listed(&stated, "\n", |license| license.copyright.clone()),
            contact: listed(&stated, "\n", |license| license.contact.clone()),
            third_party: listed(&stated, "\n", |license| license.third_party.clone()),
            further_url: None,
            terms: listed(&stated, "\n", |license| {
                let addresses = [&license.url, &license.further_url].into_iter().flatten();
                let addresses = addresses.map(|address| match license.name.is_empty() {
                    true => address.clone(),
                    false => format!("{}: {address}", license.name),
                });
                let lines: Vec<String> = addresses.chain(license.terms.clone()).collect();
                Some(lines.join("\n"))
            }),
        }),
    }
}

fn listed(
    licenses: &[&License],
    separator: &str,
    text: impl Fn(&License) -> Option<String>,
) -> Option<String> {
    let mut texts: Vec<String> = Vec::new();
    for text in licenses.iter().filter_map(|license| text(license)) {
        if !text.is_empty() && !texts.contains(&text) {
            texts.push(text);
        }
    }
    (!texts.is_empty()).then(|| texts.join(separator))
}

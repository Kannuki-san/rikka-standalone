use rikka_rk3d::{Alteration, CommercialUse, Credit, License, OwnView, Permissions, Wearers};

use crate::listed;

fn permitted(allowed: &Permissions) -> String {
    let worn_by = match allowed.worn_by {
        Wearers::Author => "worn by its author only",
        Wearers::Licensed => "worn by people the author licensed",
        Wearers::Everyone => "worn by everyone",
    };
    let commercial = match allowed.commercial {
        CommercialUse::Nobody => "no commercial use",
        CommercialUse::Individuals => "commercial use by individuals",
        CommercialUse::Everyone => "commercial use",
    };
    let credit = match allowed.credit {
        Credit::Required => "credit required",
        Credit::Unnecessary => "no credit needed",
    };
    let changes = match allowed.changes {
        Alteration::Forbidden => "no changes",
        Alteration::Private => "changes, not to be passed on",
        Alteration::Redistributable => "changes",
    };
    let refused = [
        (allowed.redistribution, "redistribution"),
        (allowed.violence, "violence"),
        (allowed.sexual_content, "sexual content"),
        (allowed.politics_and_religion, "politics and religion"),
        (allowed.hate, "hate"),
    ];
    let refused: Vec<&str> = refused
        .iter()
        .filter(|(is_allowed, _)| !is_allowed)
        .map(|(_, what)| *what)
        .collect();
    let mut text = [worn_by, commercial, credit, changes].join(", ");
    if !refused.is_empty() {
        text.push_str(&format!("; not for {}", refused.join(", ")));
    }
    text
}

pub(crate) fn describe_rights(authors: &[String], license: Option<&License>) -> String {
    let license = license.filter(|license| **license != License::default());
    let Some(license) = license else {
        return format!("by {}, license unknown", listed_or_unknown(authors));
    };
    let words = [
        ("in its own words", &license.terms),
        ("further terms at", &license.further_url),
        ("holds work of others under", &license.third_party),
    ];
    let mut text = format!("by {}, {}: ", listed_or_unknown(authors), license.title());
    text.push_str(
        &match (&license.permissions, &license.terms, &license.further_url) {
            (Some(allowed), _, _) => permitted(allowed),
            (None, None, None) => "what it allows is not said".to_owned(),
            (None, _, _) => "what it allows is said only in words".to_owned(),
        },
    );
    for (what, words) in words {
        if let Some(words) = words {
            text.push_str(&format!("; {what} {words}"));
        }
    }
    text
}

fn listed_or_unknown(authors: &[String]) -> String {
    match authors.is_empty() {
        true => "someone unknown".to_owned(),
        false => listed(authors),
    }
}

pub(crate) fn seen_by_itself(view: OwnView) -> Option<&'static str> {
    match view {
        OwnView::Auto => None,
        OwnView::Shown => Some("The figure's own eyes see all of it"),
        OwnView::Hidden => Some("The figure's own eyes do not see it"),
        OwnView::Only => Some("Only the figure's own eyes see it"),
    }
}

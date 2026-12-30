use rikka_rk3d::{
    Alteration, CommercialUse, Credit, License, OwnView, Permissions, Rights, Wearers,
};
use rikka_vrm::{
    AvatarPermission, CommercialUsage, CreditNotation, FirstPersonKind, LegacyLicense, LicenseName,
    Meta, Modification,
};

const VRM_LICENSE: &str = "VRM Public License 1.0";
const VRM_LICENSE_URL: &str = "https://vrm.dev/licenses/1.0/";

/// What the terms of an avatar allow.
#[must_use]
pub fn permissions_of(meta: &Meta) -> Permissions {
    Permissions {
        worn_by: match meta.avatar_permission {
            AvatarPermission::OnlyAuthor => Wearers::Author,
            AvatarPermission::OnlySeparatelyLicensedPerson => Wearers::Licensed,
            AvatarPermission::Everyone => Wearers::Everyone,
        },
        commercial: match meta.commercial_usage {
            CommercialUsage::PersonalNonProfit => CommercialUse::Nobody,
            CommercialUsage::PersonalProfit => CommercialUse::Individuals,
            CommercialUsage::Corporation => CommercialUse::Everyone,
        },
        credit: match meta.credit_notation {
            CreditNotation::Required => Credit::Required,
            CreditNotation::Unnecessary => Credit::Unnecessary,
        },
        changes: match meta.modification {
            Modification::Prohibited => Alteration::Forbidden,
            Modification::AllowModification => Alteration::Private,
            Modification::AllowModificationRedistribution => Alteration::Redistributable,
        },
        redistribution: meta.allow_redistribution,
        violence: meta.allow_excessively_violent_usage,
        sexual_content: meta.allow_excessively_sexual_usage,
        politics_and_religion: meta.allow_political_or_religious_usage,
        hate: meta.allow_antisocial_or_hate_usage,
    }
}

fn filled(text: Option<&String>) -> Option<String> {
    text.map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn legacy_name(license: LicenseName) -> &'static str {
    match license {
        LicenseName::RedistributionProhibited => "Redistribution prohibited",
        LicenseName::Cc0 => "CC0",
        LicenseName::CcBy => "CC BY",
        LicenseName::CcByNc => "CC BY-NC",
        LicenseName::CcBySa => "CC BY-SA",
        LicenseName::CcByNcSa => "CC BY-NC-SA",
        LicenseName::CcByNd => "CC BY-ND",
        LicenseName::CcByNcNd => "CC BY-NC-ND",
        LicenseName::Other => "",
    }
}

pub(crate) fn license_of(meta: &Meta, legacy: Option<&LegacyLicense>) -> License {
    let (name, url) = match legacy {
        Some(legacy) => (legacy_name(legacy.license).to_owned(), None),
        None => match meta.license_url.trim() {
            VRM_LICENSE_URL => (VRM_LICENSE.to_owned(), Some(VRM_LICENSE_URL.to_owned())),
            "" => (String::new(), None),
            url => {
                let known = License::named(url);
                match known.url {
                    Some(_) => (known.name, known.url),
                    None => (String::new(), Some(known.name)),
                }
            }
        },
    };
    let further_url = filled(meta.other_license_url.as_ref());
    let permission = legacy.and_then(|legacy| filled(legacy.other_permission_url.as_ref()));
    License {
        name,
        url,
        permissions: Some(permissions_of(meta)),
        copyright: filled(meta.copyright.as_ref()),
        contact: filled(meta.contact.as_ref()),
        third_party: filled(meta.third_party_licenses.as_ref()),
        terms: permission.filter(|permission| further_url.as_ref() != Some(permission)),
        further_url,
    }
}

pub(crate) fn describe(rights: Rights, meta: &mut Meta) {
    meta.authors = rights.authors;
    let Some(license) = rights.license else {
        return;
    };
    let name = Some(license.name).filter(|name| license.url.is_none() && !name.is_empty());
    let words: Vec<String> = [license.third_party, name, license.terms]
        .into_iter()
        .flatten()
        .collect();
    meta.license_url = license.url.unwrap_or_default();
    meta.copyright = license.copyright;
    meta.contact = license.contact;
    meta.third_party_licenses = (!words.is_empty()).then(|| words.join("\n"));
    meta.other_license_url = license.further_url;
    let Some(allowed) = license.permissions else {
        return;
    };
    meta.avatar_permission = match allowed.worn_by {
        Wearers::Author => AvatarPermission::OnlyAuthor,
        Wearers::Licensed => AvatarPermission::OnlySeparatelyLicensedPerson,
        Wearers::Everyone => AvatarPermission::Everyone,
    };
    meta.commercial_usage = match allowed.commercial {
        CommercialUse::Nobody => CommercialUsage::PersonalNonProfit,
        CommercialUse::Individuals => CommercialUsage::PersonalProfit,
        CommercialUse::Everyone => CommercialUsage::Corporation,
    };
    meta.credit_notation = match allowed.credit {
        Credit::Required => CreditNotation::Required,
        Credit::Unnecessary => CreditNotation::Unnecessary,
    };
    meta.modification = match allowed.changes {
        Alteration::Forbidden => Modification::Prohibited,
        Alteration::Private => Modification::AllowModification,
        Alteration::Redistributable => Modification::AllowModificationRedistribution,
    };
    meta.allow_redistribution = allowed.redistribution;
    meta.allow_excessively_violent_usage = allowed.violence;
    meta.allow_excessively_sexual_usage = allowed.sexual_content;
    meta.allow_political_or_religious_usage = allowed.politics_and_religion;
    meta.allow_antisocial_or_hate_usage = allowed.hate;
}

pub(crate) fn own_view_of(kind: FirstPersonKind) -> OwnView {
    match kind {
        FirstPersonKind::Auto => OwnView::Auto,
        FirstPersonKind::Both => OwnView::Shown,
        FirstPersonKind::ThirdPersonOnly => OwnView::Hidden,
        FirstPersonKind::FirstPersonOnly => OwnView::Only,
    }
}

pub(crate) fn first_person_of(view: OwnView) -> FirstPersonKind {
    match view {
        OwnView::Auto => FirstPersonKind::Auto,
        OwnView::Shown => FirstPersonKind::Both,
        OwnView::Hidden => FirstPersonKind::ThirdPersonOnly,
        OwnView::Only => FirstPersonKind::FirstPersonOnly,
    }
}

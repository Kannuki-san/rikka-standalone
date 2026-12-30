use rikka_rk3d::{
    Alteration, CommercialUse, Credit, License, OutfitDefinition, Permissions, Wearers,
};
use serde::Deserialize;

use crate::Told;

const AS_THE_MODEL: &str = "model";

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetRights {
    authors: Option<Vec<String>>,
    license: Option<String>,
    permissions: Option<Allowed>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Allowed {
    worn_by: Option<Wearers>,
    commercial: Option<CommercialUse>,
    credit: Option<Credit>,
    changes: Option<Alteration>,
    redistribution: Option<bool>,
    violence: Option<bool>,
    sexual_content: Option<bool>,
    politics_and_religion: Option<bool>,
    hate: Option<bool>,
}

impl Allowed {
    fn left_out(&self) -> Vec<&'static str> {
        let fields = [
            ("worn_by", self.worn_by.is_none()),
            ("commercial", self.commercial.is_none()),
            ("credit", self.credit.is_none()),
            ("changes", self.changes.is_none()),
            ("redistribution", self.redistribution.is_none()),
            ("violence", self.violence.is_none()),
            ("sexual_content", self.sexual_content.is_none()),
            (
                "politics_and_religion",
                self.politics_and_religion.is_none(),
            ),
            ("hate", self.hate.is_none()),
        ];
        fields
            .into_iter()
            .filter(|(_, is_left_out)| *is_left_out)
            .map(|(name, _)| name)
            .collect()
    }

    fn over(&self, held: Option<Permissions>) -> Told<Permissions> {
        let left_out = self.left_out();
        if held.is_none() && !left_out.is_empty() {
            return Err(format!(
                "what this license allows is not known yet, so `permissions` needs {} too",
                left_out.join(", ")
            ));
        }
        let held = held.unwrap_or_default();
        Ok(Permissions {
            worn_by: self.worn_by.unwrap_or(held.worn_by),
            commercial: self.commercial.unwrap_or(held.commercial),
            credit: self.credit.unwrap_or(held.credit),
            changes: self.changes.unwrap_or(held.changes),
            redistribution: self.redistribution.unwrap_or(held.redistribution),
            violence: self.violence.unwrap_or(held.violence),
            sexual_content: self.sexual_content.unwrap_or(held.sexual_content),
            politics_and_religion: self
                .politics_and_religion
                .unwrap_or(held.politics_and_religion),
            hate: self.hate.unwrap_or(held.hate),
        })
    }
}

impl SetRights {
    pub(crate) fn change(
        &self,
        authors: &mut Vec<String>,
        license: &mut Option<License>,
    ) -> Told<()> {
        if let Some(asked) = &self.authors {
            authors.clone_from(asked);
        }
        if let Some(name) = &self.license {
            *license = Some(License::named(name));
        }
        if let Some(allowed) = &self.permissions {
            let license = license.get_or_insert_default();
            license.permissions = Some(allowed.over(license.permissions)?);
        }
        Ok(())
    }

    pub(crate) fn change_outfit(&self, outfit: &mut OutfitDefinition) -> Told<()> {
        let is_as_the_model = self.license.as_deref() == Some(AS_THE_MODEL);
        if is_as_the_model && self.permissions.is_some() {
            return Err(
                "with the license `model` the permissions are those of the model; leave out `permissions`"
                    .to_owned(),
            );
        }
        self.change(&mut outfit.authors, &mut outfit.license)?;
        if is_as_the_model {
            outfit.license = None;
        }
        Ok(())
    }
}

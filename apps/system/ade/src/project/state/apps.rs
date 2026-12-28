use ade_chat::Offer;
use rikka_ui::MaterialSymbol;

use crate::project::realm::Realm;

use super::Project;

impl Project {
    pub(super) fn named_paths(&self, mentions: Vec<String>) -> Vec<String> {
        if self.realm == Realm::Chat {
            return mentions;
        }
        let running = self.apps.running();
        mentions
            .into_iter()
            .filter(|mention| !running.iter().any(|app| app.answers_to(mention)))
            .collect()
    }

    pub(super) fn app_offers(&self, typed: &str) -> Vec<Offer> {
        if self.realm == Realm::Chat || typed.contains('/') {
            return Vec::new();
        }
        let needle = typed.to_lowercase();
        self.apps
            .running()
            .iter()
            .filter(|app| {
                app.kit().to_lowercase().starts_with(&needle)
                    || app.title().to_lowercase().starts_with(&needle)
            })
            .map(|app| {
                Offer::mentioned(MaterialSymbol::WIDGETS, app.kit(), app.title(), app.about())
            })
            .collect()
    }
}

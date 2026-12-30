use std::cell::RefCell;
use std::collections::HashMap;

use browser_engine_settings::EngineSettings;
use browser_store::Store;
use rikka_ui::Observers;
use rikka_web::{Preferences, RuntimeBuilder, Session};

use crate::browser::Browser;
use browser_model::{ProfileId, ProfileKey};

const ASKS_WHERE_TO_SAVE: &str = "download.prompt_for_download";

#[derive(Debug, Default)]
pub(crate) struct EngineBook {
    profiles: RefCell<HashMap<ProfileId, EngineSettings>>,
    interface: RefCell<String>,
    observers: Observers,
}

impl EngineBook {
    pub(crate) fn load(&self, store: &Store, profiles: impl IntoIterator<Item = ProfileId>) {
        for profile in profiles {
            if let Err(error) = self.read(store, profile) {
                tracing::warn!(%error, "failed to read profile settings");
            }
        }
    }

    fn read(&self, store: &Store, profile: ProfileId) -> browser_store::Result<()> {
        let settings = store.profile_settings::<EngineSettings>(profile)?;
        self.profiles
            .borrow_mut()
            .insert(profile, settings.unwrap_or_default());
        Ok(())
    }

    fn is_read(&self, profile: ProfileId) -> bool {
        self.profiles.borrow().contains_key(&profile)
    }

    fn get(&self, profile: ProfileId) -> EngineSettings {
        self.observers.read();
        self.profiles
            .borrow()
            .get(&profile)
            .cloned()
            .unwrap_or_default()
    }

    fn set(&self, profile: ProfileId, settings: EngineSettings) {
        self.profiles.borrow_mut().insert(profile, settings);
        self.observers.changed();
    }

    fn adopt_interface(&self, interface: &str) -> bool {
        let mut adopted = self.interface.borrow_mut();
        if *adopted == interface {
            return false;
        }
        interface.clone_into(&mut adopted);
        true
    }

    pub(crate) fn forget(&self, profile: ProfileId) {
        if self.profiles.borrow_mut().remove(&profile).is_some() {
            self.observers.changed();
        }
    }
}

fn interface_locale() -> String {
    rikka_i18n::current_locale().to_string()
}

impl Browser {
    pub(crate) fn settings_profile(&self, key: ProfileKey) -> ProfileId {
        match key {
            ProfileKey::Persistent(profile) => profile,
            ProfileKey::Private => self.model().profiles.list()[0].id,
        }
    }

    pub(crate) fn engine_settings(&self, key: ProfileKey) -> EngineSettings {
        self.profile_settings(self.settings_profile(key))
    }

    pub(crate) fn prepare_engine(
        &self,
        profile: ProfileId,
        builder: RuntimeBuilder,
    ) -> RuntimeBuilder {
        builder
            .language(interface_locale())
            .preferences(self.web_preferences(profile))
    }

    pub(crate) fn profile_settings(&self, profile: ProfileId) -> EngineSettings {
        self.services().engine_settings.get(profile)
    }

    pub(crate) fn languages(&self, profile: ProfileId) -> Vec<String> {
        self.profile_settings(profile)
            .languages(&interface_locale())
    }

    fn web_preferences(&self, profile: ProfileId) -> Preferences {
        let preferences = self.preferences();
        self.profile_settings(profile)
            .preferences(&interface_locale(), self.pages_dark())
            .https_only(preferences.https_only())
            .download_folder(&preferences.download_folder())
            .set(ASKS_WHERE_TO_SAVE, preferences.download_asks())
    }

    pub(crate) fn refresh_engines(&self) {
        for (profile, runtime) in self.live_engines() {
            runtime.set_preferences(&self.web_preferences(profile));
        }
    }

    pub(crate) fn follow_interface_locale(&self) {
        let book = &self.services().engine_settings;
        if book.adopt_interface(&interface_locale()) {
            self.refresh_engines();
        }
    }

    pub(crate) fn dress(&self, key: ProfileKey, session: &Session) {
        let settings = self.engine_settings(key);
        session.set_user_content(settings.dress(session.user_content()));
    }

    pub(crate) fn change_engine_settings(
        &self,
        profile: ProfileId,
        change: impl FnOnce(&mut EngineSettings),
    ) {
        let book = &self.services().engine_settings;
        if !book.is_read(profile)
            && let Err(error) = book.read(&self.store(), profile)
        {
            tracing::warn!(%error, "kept unreadable profile settings unchanged");
            return;
        }
        let before = book.get(profile);
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return;
        }
        if let Err(error) = self.store().set_profile_settings(profile, &after) {
            tracing::warn!(%error, "failed to save profile settings");
        }
        book.set(profile, after.clone());
        if let Some(runtime) = self.running_engine(ProfileKey::Persistent(profile)) {
            runtime.set_preferences(&self.web_preferences(profile));
            match after.page_languages == before.page_languages {
                true => runtime.configure_blocking(&self.blocking(profile)),
                false => self.hand_over_filters(profile, &runtime),
            }
        }
        if after.user_style == before.user_style {
            return;
        }
        for (key, session) in self.live_sessions() {
            if self.settings_profile(key) == profile {
                session.set_user_content(after.dress(session.user_content()));
            }
        }
    }

    pub(crate) fn live_sessions(&self) -> Vec<(ProfileKey, Session)> {
        let model = self.model();
        model
            .windows
            .iter()
            .flat_map(|layout| layout.tabs())
            .filter_map(|tab| {
                let tab_entry = model.tab(tab)?;
                Some((tab_entry.profile, tab_entry.page().view()?.clone()))
            })
            .collect()
    }
}

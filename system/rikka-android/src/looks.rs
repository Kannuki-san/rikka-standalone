use std::sync::{Arc, Weak};
use std::thread;

use rikka_android_server::System;
use rikka_appearance::{Appearance, ResolvedAppearance};
use rikka_seam::net::SocketClient;
use rikka_seam::{Delivery, SeamClient};
use rikka_settings::seam::{Settings, protocol};
use rikka_settings::session::{appearance, language};
use rikka_settings::{Schema, Store};

const THREAD: &str = "rikka-android-looks";

fn read(schema: Schema, seam: SeamClient) -> Option<Settings> {
    Settings::mirror(schema, seam)
        .inspect_err(|error| tracing::warn!(%error, "failed to read how the desktop looks"))
        .ok()
}

/// The language the person has chosen for the desktop, if they have.
pub(crate) fn chosen_language() -> Option<String> {
    Store::open(language::schema())
        .inspect_err(|error| tracing::debug!(%error, "failed to read language of the desktop"))
        .ok()
        .and_then(|store| language::selected(&store))
}

/// Whether the desktop is dark at the moment.
pub(crate) fn is_night() -> bool {
    Appearance::current().theme().is_dark()
}

/// Makes apps dark or light and speak as the desktop does, from now on.
pub(crate) fn follow(system: &Arc<System>) -> std::io::Result<()> {
    let system = Arc::downgrade(system);
    thread::Builder::new()
        .name(THREAD.to_owned())
        .spawn(move || watch(&system))
        .map(|_| ())
}

fn watch(system: &Weak<System>) {
    let connection = match SocketClient::from_env() {
        Ok(connection) => connection,
        Err(error) => {
            tracing::debug!(%error, "desktop has no settings to follow");
            return;
        }
    };
    let mut events = connection.client().poll_events(Some(protocol::CAPABILITY));
    let mut resolved = ResolvedAppearance::new(Appearance::current());
    let mut looks = read(appearance::schema(), connection.client());
    let mut speech = read(language::schema(), connection.client());
    let mut theme = looks.as_ref().and_then(|looks| resolved.refresh(looks));
    loop {
        let Some(system) = system.upgrade() else {
            return;
        };
        let is_night = theme.take().map(|theme| theme.is_dark());
        let language = speech
            .as_ref()
            .and_then(|speech| language::selected(speech.store()));
        system.adapt(|device| {
            device.is_night = is_night.unwrap_or(device.is_night);
            if let Some(language) = language {
                device.languages = vec![language];
            }
        });
        drop(system);
        let Some(notice) = events.blocking_next() else {
            return;
        };
        theme = looks
            .as_mut()
            .and_then(|looks| resolved.apply_delivery(looks, &notice));
        if let Some(speech) = &mut speech {
            hear(speech, &notice);
        }
    }
}

fn hear(speech: &mut Settings, notice: &Delivery) {
    match notice {
        Delivery::Event(event) => {
            if let Some(changed) = protocol::changed(event, language::DOMAIN) {
                speech.apply_change(&changed);
            }
        }
        Delivery::Lagged(_) => {
            if let Err(error) = speech.refresh() {
                tracing::warn!(%error, "failed to read language of the desktop");
            }
        }
    }
}

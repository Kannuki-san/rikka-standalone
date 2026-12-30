use rikka_llm_accounts::Account;
use rikka_widgets::column;

use crate::card;
use crate::endpoint_form;
use crate::llm_settings::LlmSettings;
use crate::models;
use crate::prelude::*;
use crate::usage;

const EDITING: &str = "llm-settings.editing";
const CONNECTION: &str = "llm-settings.connection";
const USAGE: &str = "llm-settings.usage";
const MODELS: &str = "llm-settings.models";

pub(crate) fn view(settings: &LlmSettings, account: &Account) -> impl View {
    let id = account.id();
    let form = settings
        .accounts
        .form
        .as_ref()
        .filter(|form| form.edits() == Some(id));
    let is_waiting = settings.accounts.is_signing(id);

    column! {
        match form {
            Some(form) => motion::swap(EDITING, card(endpoint_form::view(form))),
            None => motion::swap(
                (CONNECTION, is_waiting),
                card(card::view(settings, account)),
            ),
        };
        usage::view(&settings.usage, account).map(|usage| motion::unfold(USAGE, card(usage)));
        if account.is_ready() || account.has_custom_models() {
            motion::unfold(MODELS, card(models::view(&settings.accounts.models, account)));
        }
    }
    .gap(Space::ROOMY)
    .fill_width()
}

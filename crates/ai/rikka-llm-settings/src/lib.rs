mod account_page;
mod accounts;
mod add;
mod card;
mod endpoint_form;
mod language;
mod leaving;
mod llm_settings;
mod model_editor;
mod models;
mod notice;
mod overview;
mod prelude;
mod rows;
mod screen;
mod signing;
mod usage;
mod wording;

pub use llm_settings::{LlmSettings, llm_settings};

pub static CATALOGS: &[(&str, &str)] = rikka_i18n::catalogs!();

use std::hash::Hash;

use rikka_llm::Trouble;
use rikka_llm_accounts::{open_verification, verification_label};

use crate::prelude::*;

pub(crate) fn notice(key: impl Hash, banner: Banner) -> Element {
    motion::unfold(
        key,
        container(banner)
            .surface()
            .radius(Corner::Panel)
            .padding(Space::NORMAL),
    )
}

pub(crate) fn warning(message: impl Into<Label>, trouble: &Trouble) -> Banner {
    let warning = banner(message).tint(palette().warning);
    match trouble.verification_url() {
        Some(url) => {
            let url = url.to_owned();
            warning.on_action(verification_label(), move || open_verification(&url))
        }
        None => warning,
    }
}

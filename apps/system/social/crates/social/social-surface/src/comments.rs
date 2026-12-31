use std::hash::Hash;

use rikka_i18n::tr;
use rikka_ui::{Element, IntoHandler};
use rikka_widgets::confirm_prompt;

const DELETING: &str = "social-comment-deleting";

pub fn delete_prompt<Marker>(
    stage: impl Hash + 'static,
    on_answer: impl IntoHandler<(bool,), (), Marker>,
) -> Vec<Element> {
    confirm_prompt(
        tr!("social.comments.delete-title"),
        tr!("social.comments.delete-body"),
        tr!("social.comments.delete"),
        on_answer,
    )
    .keyed(DELETING)
    .centered_on(stage)
    .with_scrim()
}

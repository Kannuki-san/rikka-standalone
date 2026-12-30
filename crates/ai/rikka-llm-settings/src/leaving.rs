use rikka_llm_accounts::Account;

use crate::llm_settings::LlmSettings;
use crate::prelude::*;

const PROMPT: &str = "llm-settings.leaving";

pub(crate) fn prompt(account: &Account) -> Sheet {
    let name = account.label();
    let (title, message, accept) = match account.backend() {
        Some(backend) if backend.is_subscription() => (
            tr!("llm-settings.leave.sign-out", name = name),
            tr!("llm-settings.leave.sign-out-body"),
            tr!("llm-settings.sign-out"),
        ),
        Some(_) => (
            tr!("llm-settings.leave.remove", name = name),
            tr!("llm-settings.leave.key-body"),
            tr!("llm-settings.remove"),
        ),
        None => (
            tr!("llm-settings.leave.remove", name = name),
            tr!("llm-settings.leave.endpoint-body"),
            tr!("llm-settings.remove"),
        ),
    };
    confirm_prompt(
        title,
        message,
        accept,
        |settings: &mut LlmSettings, accepted: bool| settings.answer_leaving(accepted),
    )
    .keyed(PROMPT)
}

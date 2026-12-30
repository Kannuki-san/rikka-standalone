use crate::prelude::*;
use rikka_llm_accounts::{Account, Backend, Prompt, SignIn};
use rikka_widgets::{column, row};

use crate::llm_settings::LlmSettings;
use crate::rows::{self, indented};
use crate::signing::Signing;
use crate::wording;

const DETAILS: &str = "llm-settings.details";
const ENVIRONMENT: &str = "llm-settings.environment";
const IN_USE: &str = "llm-settings.in-use";

pub(crate) fn view(settings: &LlmSettings, account: &Account) -> Element {
    if let Some(signing) = settings.accounts.signing(account.id()) {
        return waiting(account, signing).build();
    }
    let detail = detail(account);
    let detail = (!detail.is_empty()).then(|| rows::muted(detail).build());
    let is_default = settings
        .is_default(account.id())
        .then(|| motion::swap(IN_USE, rows::default_mark()));
    let beside = is_default.into_iter().chain(actions(account)).collect();
    let head = rows::header(account, detail, beside);
    let key = account.backend().and_then(|backend| key(settings, backend));

    column! {
        head;
        key.map(|key| motion::unfold(DETAILS, indented(key)));
    }
    .gap(Space::NORMAL)
    .fill_width()
    .build()
}

fn key(settings: &LlmSettings, backend: Backend) -> Option<Element> {
    let typed = settings.accounts.key(backend)?;
    Some(
        column! {
            rows::secret(
                typed,
                settings.accounts.is_revealed(backend),
                Handler::new(move |settings: &mut LlmSettings| {
                    settings.accounts.commit(backend, &mut settings.llm);
                }),
                move |settings: &mut LlmSettings| settings.accounts.toggle_reveal(backend),
            );
            if typed.is_empty() {
                environment(backend).map(|environment| motion::unfold(ENVIRONMENT, environment));
            }
        }
        .gap(Space::TIGHT)
        .fill_width()
        .build(),
    )
}

fn actions(account: &Account) -> Vec<Element> {
    let Some(backend) = account.backend() else {
        return endpoint_actions(account);
    };
    let sign_in = || {
        button(tr!("llm-settings.sign-in"))
            .secondary()
            .small()
            .on_press(move |settings: &mut LlmSettings| settings.accounts.begin(backend))
            .build()
    };

    let signs_out = backend.is_subscription();
    let mut actions = Vec::new();
    if backend.sign_in().is_interactive() && !(signs_out && account.has_credential()) {
        actions.push(sign_in());
    }
    if account.has_credential() {
        actions.push(leave(
            account,
            match signs_out {
                true => tr!("llm-settings.sign-out"),
                false => tr!("llm-settings.remove"),
            },
        ));
    }
    actions
}

fn leave(account: &Account, label: Label) -> Element {
    let id = account.id();
    button(label)
        .ghost()
        .small()
        .on_press(move |settings: &mut LlmSettings| settings.ask_to_leave(id))
        .build()
}

fn endpoint_actions(account: &Account) -> Vec<Element> {
    let id = account.id();
    vec![
        button(tr!("llm-settings.endpoint.edit"))
            .secondary()
            .small()
            .on_press(move |settings: &mut LlmSettings| {
                settings.accounts.edit_endpoint(id, &settings.llm)
            })
            .build(),
        leave(account, tr!("llm-settings.remove")),
    ]
}

fn environment(backend: Backend) -> Option<impl View> {
    let variable = backend.sign_in().variable()?;
    Some(
        text(tr!("llm-settings.from-environment", variable = variable))
            .caption()
            .muted(),
    )
}

fn waiting(account: &Account, signing: &Signing) -> impl View {
    column! {
        rows::header(
            account,
            Some(rows::asking(tr!("llm-settings.waiting")).build()),
            Vec::new(),
        );
        signing.prompt().map(|prompt| {
            indented(match prompt {
                Prompt::Browser { url } => address(url, tr!("llm-settings.browser-hint")).build(),
                Prompt::Code { url, code } => device_code(url, code).build(),
            })
        });
        row! {
            spacer().grow(1.0);
            button(tr!("llm-settings.stop"))
                .ghost()
                .small()
                .on_press(|settings: &mut LlmSettings| settings.accounts.stop());
        }
        .align_items(Align::Center);
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn address(url: &str, hint: Label) -> impl View {
    column! {
        text(hint).caption().muted();
        row! {
            text(url.to_owned())
                .caption()
                .family(Family::parse(font::JETBRAINS_MONO))
                .grow(1.0);
            copy(url);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center);
    }
    .gap(Space::TIGHT)
    .fill_width()
}

fn device_code(url: &str, code: &str) -> impl View {
    column! {
        text(tr!("llm-settings.code-hint", url = url)).caption().muted();
        row! {
            text(code.to_owned())
                .title()
                .family(Family::parse(font::JETBRAINS_MONO))
                .semibold()
                .grow(1.0);
            copy(code);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center);
    }
    .gap(Space::TIGHT)
    .fill_width()
}

fn copy(what: &str) -> impl View {
    let what = what.to_owned();
    button(
        row! {
            icon(MaterialSymbol::CONTENT_COPY).extent(Length::px(14.0));
            text(tr!("llm-settings.copy")).caption();
        }
        .gap(Space::TIGHT)
        .align_items(Align::Center),
    )
    .ghost()
    .small()
    .on_press(move || set_text_of(Selection::Clipboard, &what))
}

pub(crate) fn detail(account: &Account) -> String {
    match account.endpoint() {
        Some(endpoint) => endpoint.base().to_owned(),
        None => signed_detail(account),
    }
}

fn signed_detail(account: &Account) -> String {
    let masked = wording::masked(account.stored_key());
    match account.backend().map(Backend::sign_in) {
        Some(SignIn::Key { .. }) => masked,
        _ if !masked.is_empty() => masked,
        _ if account.has_credential() => account.identity(),
        _ => account.backend().map(hint).unwrap_or_default(),
    }
}

fn hint(backend: Backend) -> String {
    rikka_i18n::translate(&format!("llm-settings.hint.{}", backend.id()))
        .map(|hint| hint.to_string())
        .unwrap_or_default()
}

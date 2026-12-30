use crate::prelude::*;
use rikka_llm_accounts::Account;
use rikka_llm_brand::brand_mark;
use rikka_widgets::{column, row};

const GLYPH: f32 = 32.0;

const GAP: f32 = 12.0;

const INDENT: f32 = GLYPH + GAP;

pub(crate) fn header(
    account: &Account,
    detail: Option<Element>,
    beside: Vec<Element>,
) -> impl View + use<> {
    row! {
        brand_mark(account.brand(), account.label(), GLYPH);
        column! {
            text(account.label().to_owned()).label().medium();
            detail;
        }
        .gap(Space::HAIR)
        .grow(1.0);
        for beside in beside {
            beside;
        }
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
}

pub(crate) fn default_mark() -> Text {
    text(tr!("llm-settings.in-use"))
        .caption()
        .color(TextColor::Accent)
        .no_wrap()
}

pub(crate) fn indented(rows: impl View) -> impl View {
    container(rows)
        .padding(Inset::edges(0.0, 0.0, 0.0, INDENT))
        .fill_width()
}

pub(crate) fn secret<M>(
    typed: &TextDocument,
    revealed: bool,
    commit: Handler,
    reveal: impl IntoHandler<(), (), M>,
) -> impl View {
    let field = text_field(typed)
        .placeholder(tr!("llm-settings.key-placeholder"))
        .on_change(|| {})
        .on_blur(commit.clone())
        .on_submit(commit);
    revealable(field, revealed, reveal)
}

pub(crate) fn muted(label: impl Into<Label>) -> Text {
    text(label).caption().muted()
}

pub(crate) fn asking(label: impl Into<Label>) -> impl View {
    row! {
        spinner().extent(Length::px(14.0));
        muted(label);
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
}

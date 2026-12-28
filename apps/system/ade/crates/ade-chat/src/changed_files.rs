use ade_thread::ChangeSet;
use rikka_file_edit::Change;

use crate::card::{CARD_INSET, card};
use crate::chat::Labels;
use crate::code::diff_stat;
use crate::diff;
use crate::expanded::Expanded;
use crate::mono::{CODE_FONT_SIZE, mono};
use crate::prelude::*;
use crate::transcript::Transcript;
use rikka_widgets::{column, row};

const GLYPH: f32 = 14.0;
const CHEVRON: f32 = 16.0;

pub(crate) fn view<C: Labels>(call: &str, changes: &ChangeSet, expanded: &Expanded) -> Element {
    let unlisted = &changes.unlisted;
    column! {
        column_of(changes.files.iter().map(|change| {
            let open = expanded.holds_file(call, &change.path, changes.files.len());
            file::<C>(call, change, open)
        }))
        .gap(Space::SNUG)
        .fill_width();
        if !unlisted.is_empty() {
            row! {
                text(tr!("chat.changes.unlisted", count = unlisted.files as i64))
                    .caption()
                    .muted();
                diff_stat(unlisted.added, unlisted.removed);
            }
            .gap(Space::SNUG)
            .align_items(Align::Center)
            .padding(Inset::xy(CARD_INSET, 0.0));
        }
    }
    .gap(Space::SNUG)
    .fill_width()
    .build()
}

fn file<C: Labels>(call: &str, change: &Change, open: bool) -> Element {
    let has_lines = !change.hunks.is_empty();
    let named = match &change.from {
        Some(from) => format!("{from} → {}", change.path),
        None => change.path.clone(),
    };
    let heading = container(
        row! {
            icon(MaterialSymbol::DIFFERENCE)
                .extent(Length::px(GLYPH))
                .color(palette().text_muted);
            mono(named, CODE_FONT_SIZE).no_wrap().grow(1.0);
            if change.binary {
                text(tr!("chat.changes.binary")).caption().muted().no_wrap();
            }
            diff_stat(change.added, change.removed).shrink(0.0);
            if has_lines {
                expand_chevron(open, CHEVRON, palette().text_muted);
            }
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width(),
    )
    .padding(Inset::xy(CARD_INSET, 6.0))
    .fill_width();
    let heading = match has_lines {
        true => {
            let (call, path) = (call.to_owned(), change.path.clone());
            heading
                .on_press(move |transcript: &mut Transcript| {
                    transcript.open_file(call.clone(), path.clone(), !open);
                })
                .focusless()
        }
        false => heading,
    };
    let lines = (open && has_lines)
        .then(|| diff::lines::<C>(change))
        .flatten()
        .map(|lines| {
            container(lines)
                .padding(Inset::edges(0.0, 0.0, 6.0, 0.0))
                .fill_width()
        });

    card(
        column! {
            heading;
            collapsible(lines).reveals_on_open().fill_width();
        },
        Inset::NONE,
        palette().outline,
    )
    .clip_content()
    .any()
}

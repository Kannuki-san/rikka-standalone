use std::sync::Arc;

use rikka_file_edit::{Change, Line};
use rikka_syntax::Language;

use crate::card::card;
use crate::chat::Labels;
use crate::code::{self, BESIDE, Ink, Rows};
use crate::file_change::Replacement;
use crate::mono::{CODE_FONT_SIZE, mono};
use crate::prelude::*;
use rikka_widgets::column;

const GUTTER: f32 = 16.0;

pub(crate) fn changed<C: Labels>(change: &Change) -> Option<Element> {
    lines::<C>(change).map(file)
}

pub(crate) fn lines<C: Labels>(change: &Change) -> Option<Element> {
    let mut rows = Rows::upto(BESIDE);
    let language = Language::from_path(&change.path);
    let mut told = 0;

    for (index, hunk) in change.hunks.iter().enumerate() {
        if index > 0 {
            rows.push(rule);
        }
        let at = hunk.start_line;
        rows.push(move || line_number(at));
        let inked: Vec<(Ink, &str)> = hunk.lines.iter().map(inked).collect();
        let painted = code::highlighted_code(language, theme().syntax(), &inked);
        for (line, spans) in hunk.lines.iter().zip(painted) {
            told += usize::from(!matches!(line, Line::Context(_)));
            let line = line.clone();
            rows.push(move || line_row(&line, spans.clone()));
        }
    }
    rows.leave_out((change.added + change.removed).saturating_sub(told));

    rows.into_body::<C>()
}

pub(crate) fn written<C: Labels>(path: &str, text: &str) -> Option<Element> {
    let mut rows = Rows::upto(BESIDE);
    let language = Language::from_path(path);
    let lines: Vec<(Ink, &str)> = text.lines().map(|line| (Ink::Arriving, line)).collect();
    let painted = code::highlighted_code(language, theme().syntax(), &lines);
    for ((_, line), spans) in lines.iter().zip(painted) {
        let line = (*line).to_owned();
        rows.push(move || marked("+", &line, Ink::Arriving, spans.clone()));
    }

    rows.into_body::<C>().map(file)
}

pub(crate) fn replacing<C: Labels>(path: &str, edits: &[Replacement<'_>]) -> Option<Element> {
    let mut rows = Rows::upto(BESIDE);
    let language = Language::from_path(path);
    for (index, edit) in edits.iter().enumerate() {
        if index > 0 {
            rows.push(rule);
        }
        let inked: Vec<(Ink, &str)> = edit
            .old
            .lines()
            .map(|line| (Ink::Leaving, line))
            .chain(edit.new.lines().map(|line| (Ink::Arriving, line)))
            .collect();
        let painted = code::highlighted_code(language, theme().syntax(), &inked);
        for (&(ink, line), spans) in inked.iter().zip(painted) {
            let line = line.to_owned();
            let mark = match ink {
                Ink::Leaving => "-",
                _ => "+",
            };
            rows.push(move || marked(mark, &line, ink, spans.clone()));
        }
    }

    rows.into_body::<C>().map(file)
}

fn file(body: Element) -> Element {
    card(
        column! {
            body;
        },
        Inset::xy(0.0, 6.0),
        palette().outline,
    )
    .any()
}

fn line_row(line: &Line, spans: Arc<[TextSpan]>) -> Element {
    match line {
        Line::Added(text) => marked("+", text, Ink::Arriving, spans),
        Line::Removed(text) => marked("-", text, Ink::Leaving, spans),
        Line::Context(text) => marked(" ", text, Ink::Kept, spans),
    }
}

fn inked(line: &Line) -> (Ink, &str) {
    match line {
        Line::Added(text) => (Ink::Arriving, text.as_str()),
        Line::Removed(text) => (Ink::Leaving, text.as_str()),
        Line::Context(text) => (Ink::Kept, text.as_str()),
    }
}

fn line_number(at: usize) -> Element {
    marked("@@", &format!("line {at}"), Ink::Placed, code::plain())
}

fn marked(mark: &'static str, text: &str, ink: Ink, spans: Arc<[TextSpan]>) -> Element {
    let color = match ink {
        Ink::Arriving | Ink::Leaving => palette().text,
        Ink::Kept | Ink::Placed => palette().text_muted,
    };
    let gutter = mono(mark, CODE_FONT_SIZE)
        .color(color)
        .no_wrap()
        .width(GUTTER);
    code::line(gutter, text, ink, spans)
}

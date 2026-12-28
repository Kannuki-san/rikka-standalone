use ade_thread::Call;
use ade_tools::ToolAction;

use crate::call_details;
use crate::call_summary::{CallSummary, SummarizeCall};
use crate::chat::Chat;
use crate::code::diff_stat;
use crate::elapsed::elapsed;
use crate::expanded::Expanded;
use crate::file_change::{ChangedLines, FileChange};
use crate::mono::{CODE_FONT_SIZE, mono};
use crate::prelude::*;
use crate::printed::PrintedDocuments;
use crate::question_answers;
use crate::tally::Tally;
use crate::transcript::Transcript;
use rikka_widgets::{column, row};

const GLYPH: f32 = 15.0;
const CHEVRON: f32 = 16.0;
const PITCH: f32 = 1.4;
const RISE: f32 = 8.0;
const LINE_INSET: f32 = 6.0;
const NEST: f32 = GLYPH + LINE_INSET;
const RUNNING: &str = "chat-running-call";
const STATUS: &str = "chat-status";

const TALLIED_LINES: &str = "chat-tallied-lines";
const TALLIED_REST: &str = "chat-tallied-rest";
const TALLIED_FAILURES: &str = "chat-tallied-failures";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CallState {
    Settled,
    Arriving,
}

pub(crate) struct CallContext<'a> {
    pub(crate) summarizer: &'a dyn SummarizeCall,
    pub(crate) expanded: &'a Expanded,
    pub(crate) documents: &'a PrintedDocuments,
    pub(crate) state: CallState,
}

impl CallContext<'_> {
    fn arrives(&self, element: Element) -> Element {
        match self.state {
            CallState::Settled => element,
            CallState::Arriving => element.transition(fade() + offset(0.0, RISE)),
        }
    }
}

pub(crate) fn view<C: Chat>(call: &Call, context: &CallContext<'_>) -> Element {
    let summary = context.summarizer.summarize(call);
    let stands_alone = context.summarizer.stands_alone(call.tool()) && !call.is_failed();
    let content = match &summary.action {
        ToolAction::Ask { questions } if stands_alone => column! {
            line(mark(call, &summary, context.state), &summary, None, None);
            container(question_answers::view(questions, call.output()))
                .padding(nested())
                .fill_width();
        }
        .gap(Space::TIGHT)
        .fill_width()
        .build(),
        _ => {
            let id = call.id().to_owned();
            folding::<C>(call, &summary, context, move |transcript| {
                transcript.toggle_call(id.clone());
            })
        }
    };
    context.arrives(content.keyed(call.id()))
}

pub(crate) fn run<C: Chat>(first: &str, calls: &[&Call], context: &CallContext<'_>) -> Element {
    let content = match calls {
        [only] => {
            let id = only.id().to_owned();
            folding::<C>(
                only,
                &context.summarizer.summarize(only),
                context,
                move |transcript| transcript.toggle_only_call(id.clone()),
            )
        }
        _ => group::<C>(calls, context),
    };
    context.arrives(content.keyed(first))
}

pub(crate) fn running(call: &Call, others: usize, summarizer: &dyn SummarizeCall) -> Element {
    let summary = summarizer.summarize(call);
    let others = (others > 0).then(|| {
        text(tr!("chat.calls.others", count = others as i64))
            .caption()
            .muted()
            .no_wrap()
    });
    let trailing = row! {
        if let Some(others) = others {
            others;
        }
        if let Some(since) = call.running_since() {
            elapsed(since);
        }
    }
    .gap(Space::SNUG)
    .align_items(Align::Center);
    let spinner = spinner().extent(Length::px(GLYPH)).any();
    motion::swap(
        (RUNNING, call.id()),
        line(
            spinner,
            &summary,
            summary.gist.clone(),
            Some(trailing.any()),
        ),
    )
}

pub(crate) fn status(label: Label) -> Element {
    motion::swap(
        (STATUS, label.to_string()),
        pressable(
            row! {
                spinner().extent(Length::px(GLYPH));
                text(label).label().muted().no_wrap();
            }
            .gap(Space::SNUG)
            .align_items(Align::Center)
            .fill_width(),
        ),
    )
}

fn group<C: Chat>(calls: &[&Call], context: &CallContext<'_>) -> Element {
    let summaries: Vec<CallSummary<'_>> = calls
        .iter()
        .map(|call| context.summarizer.summarize(call))
        .collect();
    let mut tally = Tally::default();
    for (call, summary) in calls.iter().zip(&summaries) {
        tally.add(call, summary);
    }
    let open = context
        .expanded
        .holds_run(calls.iter().map(|call| call.id()));
    let ids: Vec<String> = calls.iter().map(|call| call.id().to_owned()).collect();
    let heading = pressable(
        row! {
            glyph(MaterialSymbol::CONSTRUCTION, palette().text_muted);
            tallied(tally.upto_edits()).muted();
            if tally.lines() != ChangedLines::default() {
                context.arrives(stat(tally.lines()).keyed(TALLIED_LINES));
            }
            if let Some(rest) = tally.past_edits() {
                context.arrives(tallied(rest).muted().build().keyed(TALLIED_REST));
            }
            if let Some(failures) = tally.failures() {
                context.arrives(tallied(failures).danger().build().keyed(TALLIED_FAILURES));
            }
            expand_chevron(open, CHEVRON, palette().text_muted);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width(),
    )
    .on_press(move |transcript: &mut Transcript| transcript.toggle_run(&ids))
    .focusless();

    let members = open.then(|| {
        container(
            column_of(calls.iter().zip(&summaries).map(|(call, summary)| {
                let id = call.id().to_owned();
                let member = folding::<C>(call, summary, context, move |transcript| {
                    transcript.toggle_call(id.clone());
                });
                context.arrives(member.keyed(call.id()))
            }))
            .fill_width(),
        )
        .padding(nested())
        .fill_width()
    });

    column! {
        heading;
        collapsible(members).reveals_on_open().fill_width();
    }
    .fill_width()
    .build()
}

fn tallied(content: impl Into<Label>) -> Text {
    text(content).label().no_wrap().odometer(Counting::Up)
}

fn stat(lines: ChangedLines) -> Element {
    diff_stat(lines.added, lines.removed).shrink(0.0).build()
}

fn folding<C: Chat>(
    call: &Call,
    summary: &CallSummary<'_>,
    context: &CallContext<'_>,
    toggle: impl Fn(&mut Transcript) + 'static,
) -> Element {
    let has_details = call_details::has_any(call, summary);
    let open = has_details && context.expanded.holds(call.id());
    let change = FileChange::of(call, &summary.action);
    let trailing = has_details.then(|| {
        row! {
            if let Some(change) = change {
                stat(change.lines());
            }
            expand_chevron(open, CHEVRON, palette().text_muted);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .any()
    });
    let heading = line(
        mark(call, summary, context.state),
        summary,
        summary.gist.clone(),
        trailing,
    );
    let heading = match has_details {
        true => heading.on_press(toggle).focusless(),
        false => heading,
    };
    let details = open.then(|| {
        container(call_details::view::<C>(
            call,
            summary,
            context.documents,
            context.expanded,
        ))
        .padding(nested())
        .fill_width()
    });

    column! {
        heading;
        collapsible(details)
            .lead(Space::TIGHT)
            .reveals_on_open()
            .fill_width();
    }
    .fill_width()
    .build()
}

fn line(
    mark: Element,
    summary: &CallSummary<'_>,
    gist: Option<String>,
    trailing: Option<Element>,
) -> Container {
    let gist = gist.map(|gist| match summary.action {
        ToolAction::Command { .. } => mono(gist, CODE_FONT_SIZE),
        _ => text(gist).label(),
    });
    pressable(
        row! {
            mark;
            text(summary.name.clone())
                .label()
                .medium()
                .color(palette().text)
                .no_wrap();
            if let Some(gist) = gist {
                gist.muted().no_wrap().grow(1.0);
            }
            if let Some(trailing) = trailing {
                trailing;
            }
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width(),
    )
}

fn pressable(line: Flex) -> Container {
    container(line.min_height(Length::px(line_height())))
        .radius(Corner::Item)
        .padding(Inset::xy(LINE_INSET, 2.0))
        .fill_width()
}

fn nested() -> Inset {
    Inset::edges(0.0, 0.0, 0.0, NEST)
}

fn mark(call: &Call, summary: &CallSummary<'_>, state: CallState) -> Element {
    let running = call.is_running();
    let mark = match (running, call.is_failed()) {
        (true, _) => spinner().extent(Length::px(GLYPH)).any(),
        (false, true) => glyph(MaterialSymbol::ERROR, palette().danger),
        (false, false) => glyph(summary.symbol, palette().text_muted),
    };
    match state {
        CallState::Arriving => mark.transition(fade_scale()).keyed(running),
        CallState::Settled => mark,
    }
}

fn glyph(symbol: MaterialSymbol, color: Color) -> Element {
    icon(symbol).extent(Length::px(GLYPH)).color(color).any()
}

fn line_height() -> f32 {
    (env().font_size * TextRole::Label.scale() * PITCH).round()
}

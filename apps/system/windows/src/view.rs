use rikka_app::prelude::*;
use rikka_format::format_bytes;
use rikka_nt_launch::{Preparation, RUNTIMES_BYTES, RUNTIMES_DISK_BYTES};
use rikka_nt_provision::{DISK_BYTES, DOWNLOAD_BYTES, Phase, Progress};
use rikka_ui::Element;
use rikka_widgets::{column, row};

use crate::opener::{Opener, Stage, Stranger};

const EMBLEM: f32 = 44.0;

pub(crate) fn view(opener: &Opener) -> impl View {
    let content = match &opener.stage {
        Stage::Reading => motion::swap("reading", waiting(tr!("windows.reading"))),
        Stage::Offer => motion::swap("offer", offer()),
        Stage::Downloading(status) => motion::swap("downloading", downloading(status.as_ref())),
        Stage::Preparing(step) => motion::swap("preparing", preparing(*step)),
        Stage::Stranger(stranger) => motion::swap("stranger", ask(stranger)),
        Stage::Failed(reason) => motion::swap("failed", failed(reason)),
    };
    container(content).padding(Inset::all(Space::WIDE)).fill()
}

fn page(
    symbol: MaterialSymbol,
    tint: Color,
    heading: impl Into<Label>,
    body: impl View,
    buttons: impl View,
) -> Element {
    column! {
        icon(symbol).filled().extent(Length::px(EMBLEM)).color(tint);
        text(heading).title().bold().fill_width();
        container(body).grow(1.0).fill_width();
        buttons;
    }
    .gap(Space::NORMAL)
    .align_items(Align::Start)
    .fill()
    .any()
}

fn choices(
    aside: Option<Element>,
    cancel: impl Into<Label>,
    on_cancel: fn(&mut Opener),
    action: Option<Element>,
) -> Element {
    row! {
        aside;
        spacer().grow(1.0);
        button(text(cancel)).ghost().on_press(on_cancel);
        action;
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
    .any()
}

fn waiting(message: Label) -> Element {
    container(
        column! {
            spinner().extent(Length::px(32.0));
            text(message).label().muted();
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center),
    )
    .center()
    .fill()
    .any()
}

fn offer() -> Element {
    let sizes = tr!(
        "windows.offer.body",
        download = &format_bytes(DOWNLOAD_BYTES + RUNTIMES_BYTES),
        disk = &format_bytes(DISK_BYTES + RUNTIMES_DISK_BYTES)
    );
    let body = column! {
        text(sizes).label().fill_width();
        text(tr!("windows.offer.terms")).caption().muted().fill_width();
    }
    .gap(Space::SNUG)
    .fill_width();
    let terms = button(text(tr!("windows.offer.read-terms")))
        .ghost()
        .on_press(Opener::read_terms)
        .any();
    let accept = button(labelled(
        MaterialSymbol::DOWNLOAD,
        tr!("windows.offer.accept"),
    ))
    .primary()
    .on_press(Opener::download)
    .any();
    page(
        MaterialSymbol::WINDOW,
        palette().accent,
        tr!("windows.offer.title"),
        body,
        choices(
            Some(terms),
            tr!("windows.action.cancel"),
            Opener::leave,
            Some(accept),
        ),
    )
}

fn downloading(progress: Option<&Progress>) -> Element {
    let copying = progress.filter(|progress| progress.phase == Phase::Copying);
    let phase = match progress.map(|progress| progress.phase) {
        None | Some(Phase::Preparing) => tr!("windows.download.connecting"),
        Some(Phase::Copying) => tr!("windows.download.running"),
        Some(Phase::Finishing) => tr!("windows.download.finishing"),
    };
    let bar = match copying.and_then(Progress::fraction) {
        Some(fraction) => rikka_widgets::progress(fraction as f32).fill_width().any(),
        None => progress_indeterminate().fill_width().any(),
    };
    let remaining =
        copying
            .and_then(|progress| progress.remaining)
            .map(|left| match left.as_secs() {
                seconds @ 0..60 => tr!("windows.download.seconds-left", count = seconds as i64),
                seconds => tr!(
                    "windows.download.minutes-left",
                    count = seconds.div_ceil(60) as i64
                ),
            });
    let share = copying
        .and_then(Progress::fraction)
        .map(|fraction| format!("{:.0}%", fraction * 100.0));
    let body = column! {
        bar;
        row! {
            text(share.unwrap_or_default()).caption().muted().tabular();
            spacer().grow(1.0);
            remaining.map(|remaining| text(remaining).caption().muted().tabular());
        }
        .fill_width();
    }
    .gap(Space::SNUG)
    .fill_width();
    page(
        MaterialSymbol::DOWNLOADING,
        palette().accent,
        phase,
        body,
        choices(None, tr!("windows.action.stop"), Opener::pause, None),
    )
}

fn preparing(step: Preparation) -> Element {
    match step {
        Preparation::Windows => waiting(tr!("windows.preparing")),
        Preparation::Runtimes { done, total } => waiting(tr!(
            "windows.preparing-runtimes",
            place = done as i64 + 1,
            count = total as i64
        )),
    }
}

fn ask(stranger: &Stranger) -> Element {
    let maker = match &stranger.maker {
        Some(maker) => tr!("windows.stranger.maker", name = maker.as_str()),
        None => tr!("windows.stranger.no-maker"),
    };
    let body = column! {
        text(stranger.name.clone()).label().semibold().fill_width();
        text(maker).caption().muted().fill_width();
        text(stranger.folder.clone()).caption().muted().fill_width();
        text(tr!("windows.stranger.body")).label().fill_width();
    }
    .gap(Space::SNUG)
    .fill_width();
    let run = button(labelled(
        MaterialSymbol::PLAY_ARROW,
        tr!("windows.action.run"),
    ))
    .primary()
    .on_press(Opener::trust)
    .any();
    page(
        MaterialSymbol::SHIELD_QUESTION,
        palette().warning,
        tr!("windows.stranger.title"),
        body,
        choices(None, tr!("windows.action.cancel"), Opener::leave, Some(run)),
    )
}

fn failed(reason: &str) -> Element {
    let again = button(labelled(
        MaterialSymbol::REFRESH,
        tr!("windows.action.again"),
    ))
    .primary()
    .on_press(Opener::start)
    .any();
    page(
        MaterialSymbol::ERROR,
        palette().danger,
        tr!("windows.failed.title"),
        text(reason.to_owned()).label().fill_width(),
        choices(
            None,
            tr!("windows.action.close"),
            Opener::leave,
            Some(again),
        ),
    )
}

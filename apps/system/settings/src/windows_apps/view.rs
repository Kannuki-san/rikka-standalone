use rikka_app::prelude::*;
use rikka_widgets::{column, row};

use super::component::WindowsApps;
use super::pane::Pane;
use super::{advanced, apps, options};
use crate::notice::{acting_notice, notice};

const LOADING: &str = "settings-windows-apps-loading";
const ABSENT: &str = "settings-windows-apps-absent";
const PRESENT: &str = "settings-windows-apps-present";
const RESETTING: &str = "settings-windows-apps-resetting";

pub(crate) fn view(page: &WindowsApps) -> impl View {
    column! {
        page.failure().map(|reason| {
            notice(
                MaterialSymbol::ERROR,
                palette().danger,
                tr!("settings.windows-apps.failed", reason = reason),
            )
        });
        match page.reading() {
            _ if page.is_resetting() => {
                motion::swap(RESETTING, waiting(tr!("settings.windows-apps.resetting")))
            }
            None => motion::swap(LOADING, waiting(tr!("settings.windows-apps.reading"))),
            Some(reading) if !reading.is_ready() => motion::swap(
                ABSENT,
                acting_notice(
                    MaterialSymbol::DOWNLOAD,
                    palette().accent,
                    tr!("settings.windows-apps.absent"),
                    tr!("settings.windows-apps.prepare"),
                    WindowsApps::prepare,
                ),
            ),
            Some(reading) => motion::swap(
                PRESENT,
                column! {
                    segmented(page.pane().index())
                        .segments(Pane::ALL.map(Pane::title))
                        .on_select(|page: &mut WindowsApps, index: usize| {
                            page.show(Pane::from_index(index));
                        })
                        .fill_width();
                    page_stack(
                        page.pane().index(),
                        match page.pane() {
                            Pane::Apps => apps::view(page, reading),
                            Pane::Options => options::view(page, reading),
                            Pane::Advanced => advanced::view(page, reading),
                        },
                    )
                    .fill_width();
                }
                .gap(Space::ROOMY)
                .fill_width(),
            ),
        }
    }
    .gap(Space::ROOMY)
    .fill_width()
}

fn waiting(message: Label) -> impl View {
    row! {
        spinner();
        text(message).label().muted();
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
}

pub(super) fn line(
    picture: impl View,
    title: impl Into<Label>,
    detail: impl Into<Label>,
    action: impl View,
) -> Element {
    row! {
        picture;
        column! {
            text(title).label().semibold().no_wrap().fill_width();
            text(detail).caption().muted().no_wrap().fill_width();
        }
        .gap(Space::HAIR)
        .grow(1.0)
        .min_width(0.0);
        action;
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
    .any()
}

pub(super) fn symbol(symbol: MaterialSymbol) -> impl View {
    icon(symbol)
        .extent(Length::px(20.0))
        .color(palette().text_muted)
}

use std::path::Path;

use modeler_workshop::{Level, Shown, Work};
use rikka_app::prelude::*;
use rikka_physics_trial::Act;
use rikka_ui::Action;
use rikka_viewport::viewport;
use rikka_widgets::{column, row};

use crate::grip::Grip;
use crate::watching::{Doing, Watching};

const INSET: f32 = 14.0;
const GLYPH: f32 = 18.0;
const WIDEST: f32 = 560.0;

pub(crate) fn view(watching: &Watching) -> impl View {
    let body = match (&watching.shown, &watching.refused) {
        (Some(shown), _) => motion::swap("model", stage(watching, shown)),
        (None, Some(reason)) => motion::swap(
            "failed",
            status_page(
                MaterialSymbol::ERROR,
                tr!("modeler.failed", reason = reason.as_str()),
            )
            .fill(),
        ),
        (None, None) => motion::swap(
            "empty",
            status_page(MaterialSymbol::DEPLOYED_CODE, tr!("modeler.empty")).fill(),
        ),
    };
    container(body).fill()
}

fn stage(watching: &Watching, shown: &Shown) -> impl View {
    let grip = Grip {
        scene: std::sync::Arc::clone(&watching.scene),
        on_travel: Action::new(Watching::travelled),
        on_point: Action::new(|watching: &mut Watching, at, size| watching.point(at, size)),
    };
    let mut layers = vec![
        container(viewport(&watching.viewport).fill())
            .background(palette().background)
            .fill()
            .any(),
        Element::new(grip).position(0.0, 0.0).fill().any(),
        title(watching, shown)
            .pinned(Pin::TopStart, INSET, INSET)
            .any(),
        tools(watching).pinned(Pin::TopEnd, INSET, INSET).any(),
    ];
    let mut told = Vec::new();
    told.extend(watching.refused.as_deref().map(outdated));
    told.extend(watching.pointed.as_deref().map(pointed));
    told.extend(watching.doing.as_ref().map(caption));
    layers.push(
        column_of(told)
            .gap(Space::SNUG)
            .align_items(Align::Start)
            .pinned(Pin::BottomStart, INSET, INSET)
            .any(),
    );
    column_of(layers).fill()
}

fn chip(content: impl View) -> Container {
    container(content)
        .surface()
        .radius(Corner::Panel)
        .padding(Inset::xy(12.0, 8.0))
}

fn title(watching: &Watching, shown: &Shown) -> Container {
    let document = &shown.document;
    let triangles: usize = document
        .parts()
        .map(|(_, part)| part.mesh.triangle_count())
        .sum();
    let count = |level: Level| {
        let findings = watching.findings.iter();
        findings.filter(|finding| finding.level() == level).count()
    };
    let (errors, warnings) = (count(Level::Error), count(Level::Warning));
    let standing = match (&shown.path, &watching.unwritten) {
        (None, _) => Some(tr!("modeler.no_file")),
        (Some(_), Some(reason)) => Some(tr!("modeler.unwritten", reason = reason.as_str())),
        (Some(_), None) => None,
    };
    chip(
        column! {
            text(document.info.name.clone()).label().no_wrap();
            row! {
                text(tr!("modeler.triangles", count = triangles))
                    .caption()
                    .muted()
                    .no_wrap()
                    .odometer(Counting::Value(triangles as f64));
                if errors > 0 {
                    motion::advance("errors", text(tr!("modeler.errors", count = errors))
                        .caption()
                        .color(palette().danger)
                        .no_wrap()
                        .odometer(Counting::Value(errors as f64)));
                }
                if warnings > 0 {
                    motion::advance("warnings", text(tr!("modeler.warnings", count = warnings))
                        .caption()
                        .muted()
                        .no_wrap()
                        .odometer(Counting::Value(warnings as f64)));
                }
            }
            .gap(Space::SNUG);
            standing.map(|standing| {
                motion::unfold(standing.to_string(), text(standing.clone()).caption().muted())
            });
        }
        .gap(Space::TIGHT),
    )
}

fn tools(watching: &Watching) -> impl View + Styled {
    row! {
        if !watching.is_following {
            motion::mark(
                "follow",
                button(text(tr!("modeler.follow")))
                    .secondary()
                    .small()
                    .on_press(Watching::follow),
            );
        }
        button(icon(MaterialSymbol::FIT_SCREEN).extent(Length::px(GLYPH)))
            .secondary()
            .small()
            .icon_only()
            .on_press(Watching::whole)
            .tooltip(tr!("modeler.recenter"));
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
}

fn outdated(reason: &str) -> Element {
    let reason = tr!("modeler.failed", reason = reason);
    motion::unfold(
        "outdated",
        chip(text(reason).caption().color(palette().danger)).max_width(WIDEST),
    )
}

fn pointed(place: &str) -> Element {
    let is_hosted = rikka_assist::is_hosted();
    let said = match is_hosted {
        true => tr!("modeler.pointed", place = place),
        false => Label::from(place),
    };
    motion::unfold(
        ("pointed", place),
        chip(
            row! {
                icon(MaterialSymbol::LOCATION_ON)
                    .extent(Length::px(GLYPH))
                    .color(palette().accent);
                text(said).caption().shrink(1.0);
                if !is_hosted {
                    copy_button(place);
                }
            }
            .gap(Space::SNUG)
            .align_items(Align::Center),
        )
        .max_width(WIDEST),
    )
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn moving(act: Act) -> Label {
    match act {
        Act::Stand => tr!("modeler.act.stand"),
        Act::Walk => tr!("modeler.act.walk"),
        Act::Turn => tr!("modeler.act.turn"),
        Act::Jump => tr!("modeler.act.jump"),
        Act::ShakeHead => tr!("modeler.act.shake_head"),
        Act::Crouch => tr!("modeler.act.crouch"),
    }
}

fn wording(doing: &Doing) -> (MaterialSymbol, Label) {
    match (&doing.work, doing.act) {
        (Work::Looking | Work::Editing(_), Some(act)) => {
            (MaterialSymbol::DIRECTIONS_RUN, moving(act))
        }
        (Work::Looking, None) => (MaterialSymbol::VISIBILITY, tr!("modeler.doing.looking")),
        (Work::Reading, _) => (MaterialSymbol::LIST, tr!("modeler.doing.reading")),
        (Work::Measuring(part), _) => (
            MaterialSymbol::STRAIGHTEN,
            tr!("modeler.doing.measuring", part = part.to_string().as_str()),
        ),
        (Work::Checking, _) => (MaterialSymbol::FACT_CHECK, tr!("modeler.doing.checking")),
        (Work::Editing(name), None) => (MaterialSymbol::EDIT, Label::from(name.as_str())),
        (Work::Hanging(name), _) => (
            MaterialSymbol::IMAGE,
            tr!("modeler.doing.hanging", name = name.as_str()),
        ),
        (Work::Travelling, _) => (MaterialSymbol::HISTORY, tr!("modeler.doing.travelling")),
        (Work::Beginning(name), _) => (
            MaterialSymbol::DEPLOYED_CODE,
            tr!("modeler.doing.beginning", name = name.as_str()),
        ),
        (Work::Opening(path), _) => (
            MaterialSymbol::FOLDER_OPEN,
            tr!("modeler.doing.opening", name = file_name(path).as_str()),
        ),
        (Work::Saving, _) => (MaterialSymbol::SAVE, tr!("modeler.doing.saving")),
        (Work::Exporting(path), _) => (
            MaterialSymbol::FILE_EXPORT,
            tr!("modeler.doing.exporting", name = file_name(path).as_str()),
        ),
    }
}

fn caption(doing: &Doing) -> Element {
    let (symbol, label) = wording(doing);
    let color = match doing.was_refused {
        true => palette().danger,
        false => palette().accent,
    };
    let mark = match doing.is_over {
        true => motion::mark("over", icon(symbol).extent(Length::px(GLYPH)).color(color)),
        false => motion::mark("busy", spinner().extent(Length::px(GLYPH))),
    };
    chip(
        row! {
            mark;
            motion::roll(label.to_string(), text(label).label().shrink(1.0));
            if doing.was_refused {
                motion::advance(
                    "refused",
                    text(tr!("modeler.refused")).caption().muted().no_wrap(),
                );
            }
        }
        .gap(Space::SNUG)
        .align_items(Align::Center),
    )
    .max_width(WIDEST)
    .any()
    .keyed("caption")
}

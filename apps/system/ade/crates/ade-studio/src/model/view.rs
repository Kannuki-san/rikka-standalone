use ade_model_workshop::{Level, Shown, Work};
use rikka_app::prelude::*;
use rikka_format::display_file_name;
use rikka_physics_trial::Act;
use rikka_ui::Action;
use rikka_viewport::viewport;
use rikka_widgets::{column, row};

use crate::chrome::{self, Doing, GLYPH, INSET, chip};
use crate::model::grip::Grip;
use crate::model::watching::Watching;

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
    let failure = |reason: &str| chrome::trouble(tr!("modeler.failed", reason = reason));
    told.extend(watching.refused.as_deref().map(failure));
    told.extend(watching.pointed.as_deref().map(chrome::pointed));
    let doing = watching.doing.as_ref();
    told.extend(doing.map(|doing| caption(doing, watching.act)));
    layers.push(chrome::told(told));
    column_of(layers).fill()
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
        (Some(_), Some(reason)) => Some(tr!("studio.unwritten", reason = reason.as_str())),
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
            .tooltip(tr!("studio.show_all"));
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
}

fn moving(act: Act) -> Label {
    match act {
        Act::Stand => tr!("modeler.act.stand"),
        Act::Walk => tr!("modeler.act.walk"),
        Act::Turn => tr!("modeler.act.turn"),
        Act::Jump => tr!("modeler.act.jump"),
        Act::ShakeHead => tr!("modeler.act.shake_head"),
        Act::Crouch => tr!("modeler.act.crouch"),
        Act::RaiseArms => tr!("modeler.act.raise_arms"),
        Act::Sit => tr!("modeler.act.sit"),
    }
}

fn wording(work: &Work, act: Option<Act>) -> (MaterialSymbol, Label) {
    match (work, act) {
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
        (Work::Wearing, _) => (MaterialSymbol::CHECKROOM, tr!("modeler.doing.wearing")),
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
            tr!(
                "modeler.doing.opening",
                name = display_file_name(path).as_str()
            ),
        ),
        (Work::Saving, _) => (MaterialSymbol::SAVE, tr!("modeler.doing.saving")),
        (Work::Exporting(path), _) => (
            MaterialSymbol::FILE_EXPORT,
            tr!(
                "modeler.doing.exporting",
                name = display_file_name(path).as_str()
            ),
        ),
    }
}

fn caption(doing: &Doing<Work>, act: Option<Act>) -> Element {
    let (symbol, label) = wording(&doing.work, act);
    chrome::caption(symbol, label, doing.progress)
}

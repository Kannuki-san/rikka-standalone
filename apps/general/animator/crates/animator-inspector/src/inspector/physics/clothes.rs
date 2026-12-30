use animator_cast::Figure;
use animator_cloth::{feel_of, felt, pull_at, pull_share};
use animator_ui::{fasteners_label, fold, framed, glyph, heading, labelled};
use animator_wardrobe::{Closed, Outfit, Travel};
use rikka_app::prelude::*;
use rikka_model::{Fabric, FabricMeasure, Fastener, FastenerKind, Garment, Garments, Sliders};
use rikka_physics_tailor::{Strength, fastener_place};

use super::tuning::dial_slider;
use crate::{Desk, Dial, wording};

const FELT: [FabricMeasure; 5] = [
    FabricMeasure::Weight,
    FabricMeasure::Bend,
    FabricMeasure::Stretch,
    FabricMeasure::Friction,
    FabricMeasure::Damping,
];
const GLYPH: f32 = 16.0;
const RESTING: f32 = 0.5;
const USUAL_STRENGTH: f32 = 40.0;

pub(super) fn clothes(desk: Desk<'_>, figure: &Figure, garments: &Garments) -> Vec<Element> {
    let mut number = 0;
    garments
        .garments
        .iter()
        .map(|garment| {
            let first = number;
            number += garment.fasteners.len();
            motion::unfold(
                garment.name.clone(),
                garment_card(desk, figure, garment, first),
            )
        })
        .collect()
}

fn garment_card(desk: Desk<'_>, figure: &Figure, garment: &Garment, first: usize) -> Element {
    let is_open = desk.controls().open_garment.as_deref() == Some(garment.name.as_str());
    let name = garment.name.clone();
    let mut parts = vec![
        row_of([
            fold(is_open)
                .ghost()
                .on_press(desk.act(move |studio| {
                    motion::reshape();
                    studio.unfold_garment(&name);
                }))
                .any(),
            icon(MaterialSymbol::CHECKROOM)
                .extent(Length::px(GLYPH))
                .any(),
            heading(Label::from(garment.title.clone())),
        ])
        .gap(Space::TIGHT)
        .align_items(Align::Center)
        .fill_width()
        .any(),
    ];
    if let Some(fabric) = garment.fabrics.first() {
        parts.push(fabric_row(desk, garment, fabric));
        if is_open {
            parts.extend(FELT.map(|measure| {
                motion::unfold(measure.name(), feel_row(desk, garment, fabric, measure))
            }));
        }
    }
    if !garment.fasteners.is_empty() {
        parts.push(text(fasteners_label()).caption().muted().no_wrap().any());
        parts.extend(garment.fasteners.iter().enumerate().map(|(at, fastener)| {
            motion::unfold(
                fastener.name.clone(),
                fastener_rows(desk, figure, garment, at, first + at, fastener),
            )
        }));
    }
    framed(parts)
}

fn fabric_row(desk: Desk<'_>, garment: &Garment, fabric: &Fabric) -> Element {
    let chosen = Fabric::ALL.iter().position(|(_, known)| known == fabric);
    let name = garment.name.clone();
    let known = Fabric::ALL.iter().map(|(name, _)| wording::fabric(name));
    let own = chosen.is_none().then(|| tr!("animator.cloth.fabric.own"));
    let kinds = combo(chosen.unwrap_or(Fabric::ALL.len()))
        .options(known.chain(own))
        .on_select(desk.act_with(move |studio, index: usize| {
            if let Some((_, fabric)) = Fabric::ALL.get(index) {
                studio.set_fabric(&name, Some(*fabric));
            }
        }))
        .focusless()
        .control_size(ControlSize::Small)
        .fill_width();
    let name = garment.name.clone();
    let is_changed = desk
        .chosen_figure()
        .is_some_and(|figure| figure.cloth.cloth_settings().fabric(&name).is_some());
    let reset = glyph(MaterialSymbol::RESTART_ALT)
        .ghost()
        .enabled(is_changed)
        .on_press(desk.act(move |studio| studio.set_fabric(&name, None)))
        .tooltip(tr!("animator.cloth.fabric.reset"));
    labelled(tr!("animator.cloth.fabric.title"), kinds, Some(reset))
}

fn feel_row(desk: Desk<'_>, garment: &Garment, fabric: &Fabric, measure: FabricMeasure) -> Element {
    let dial = Dial::Fabric(measure);
    let value = desk
        .cloth_draft(dial)
        .unwrap_or_else(|| feel_of(fabric, measure));
    let (name, fabric) = (garment.name.clone(), *fabric);
    labelled(
        wording::feel(measure),
        dial_slider(
            desk,
            dial,
            slider(value),
            wording::feel_ends(measure),
            move |studio, value| {
                studio.set_fabric(&name, Some(felt(fabric, measure, value)));
            },
        ),
        None,
    )
}

fn symbol(kind: FastenerKind) -> MaterialSymbol {
    match kind {
        FastenerKind::Button | FastenerKind::Snap => MaterialSymbol::RADIO_BUTTON_CHECKED,
        FastenerKind::Hook => MaterialSymbol::PHISHING,
        FastenerKind::Zipper(_) => MaterialSymbol::FOLDER_ZIP,
        FastenerKind::Tape => MaterialSymbol::VIEW_WEEK,
        FastenerKind::Buckle => MaterialSymbol::LINK,
        FastenerKind::Lacing => MaterialSymbol::AIRWARE,
        FastenerKind::Tie => MaterialSymbol::ALL_INCLUSIVE,
    }
}

fn key_button(desk: Desk<'_>, outfit: &Outfit, fastener: &str, frame: u32) -> Element {
    let is_here = outfit.fasteners.key(fastener, frame).is_some();
    let is_keyed = !outfit.fasteners.keys(fastener).is_empty();
    let name = fastener.to_owned();
    let key = glyph(MaterialSymbol::DIAMOND)
        .on_press(desk.act(move |studio| studio.toggle_fastener_key(&name)));
    let key = match (is_here, is_keyed) {
        (true, _) => key.primary().any(),
        (false, true) => key.secondary().any(),
        (false, false) => key.ghost().opacity(RESTING).any(),
    };
    key.tooltip(match is_here {
        true => tr!("animator.tip.remove_key"),
        false => tr!("animator.tip.key"),
    })
}

fn fastener_rows(
    desk: Desk<'_>,
    figure: &Figure,
    garment: &Garment,
    at: usize,
    number: usize,
    fastener: &Fastener,
) -> Element {
    let frame = desk.transport().frame();
    let outfit = &figure.take.outfit;
    let travel = Travel::of(fastener.kind);
    let closed = outfit.closed(&fastener.name, frame as f32, travel);
    let is_open = desk.controls().open_fastener.as_deref() == Some(fastener.name.as_str());
    let name = fastener.name.clone();
    let mut heading = vec![
        fold(is_open)
            .ghost()
            .on_press(desk.act(move |studio| {
                motion::reshape();
                studio.unfold_fastener(&name);
            }))
            .any(),
        icon(symbol(fastener.kind)).extent(Length::px(GLYPH)).any(),
        text(fastener.title.clone())
            .caption()
            .no_wrap()
            .grow(1.0)
            .any(),
        key_button(desk, outfit, &fastener.name, frame),
    ];
    let mut rows = Vec::new();
    match travel {
        Travel::Snaps => {
            let name = fastener.name.clone();
            let toggle = switch(!closed.is_open())
                .control_size(ControlSize::Small)
                .on_toggle(desk.act_with(move |studio, _: bool| {
                    studio.close_fastener(&name, closed.toggled());
                }))
                .any()
                .tooltip(tr!("animator.cloth.fastener.closed_tip"));
            heading.push(toggle);
        }
        Travel::Slides => {
            rows.push(slid(desk, fastener, closed, Dial::ClosedTo(number)));
            if fastener.kind == FastenerKind::Zipper(Sliders::Two) {
                rows.push(slid(desk, fastener, closed, Dial::ClosedFrom(number)));
            }
        }
    }
    if is_open {
        rows.push(motion::unfold(
            "strength",
            strength_row(desk, fastener, number),
        ));
        if let Some(place) = fastener_place(&figure.model, garment, at) {
            rows.push(motion::unfold(
                "place",
                place_row(desk, fastener, place, number),
            ));
        }
    }
    let heading = row_of(heading)
        .gap(Space::TIGHT)
        .align_items(Align::Center)
        .fill_width()
        .any();
    column_of(std::iter::once(heading).chain(rows))
        .gap(Space::NONE)
        .fill_width()
        .any()
}

fn slid(desk: Desk<'_>, fastener: &Fastener, closed: Closed, dial: Dial) -> Element {
    let is_upper = matches!(dial, Dial::ClosedTo(_));
    let value = desk.cloth_draft(dial).unwrap_or(match is_upper {
        true => closed.to,
        false => closed.from,
    });
    let name = fastener.name.clone();
    labelled(
        match is_upper {
            true => tr!("animator.cloth.fastener.upper"),
            false => tr!("animator.cloth.fastener.lower"),
        },
        dial_slider(
            desk,
            dial,
            slider(value),
            (
                tr!("animator.cloth.fastener.start"),
                tr!("animator.cloth.fastener.end"),
            ),
            move |studio, value| {
                let closed = match is_upper {
                    true => closed.ending_at(value),
                    false => closed.beginning_at(value),
                };
                studio.close_fastener(&name, closed);
            },
        ),
        None,
    )
}

fn strength_row(desk: Desk<'_>, fastener: &Fastener, number: usize) -> Element {
    let name = fastener.name.clone();
    let tears = switch(fastener.strength.is_some())
        .control_size(ControlSize::Small)
        .on_toggle(desk.act_with(move |studio, on: bool| {
            motion::reshape();
            let strength = Strength::of(on.then_some(USUAL_STRENGTH));
            studio.set_fastener_strength(&name, strength);
        }));
    let mut rows = vec![labelled(
        tr!("animator.cloth.fastener.tears"),
        row_of([tears.any(), spacer().grow(1.0).any()])
            .fill_width()
            .any(),
        None,
    )];
    if let Some(newtons) = fastener.strength {
        let dial = Dial::Strength(number);
        let value = desk
            .cloth_draft(dial)
            .unwrap_or_else(|| pull_share(newtons));
        let name = fastener.name.clone();
        rows.push(motion::unfold(
            "pull",
            labelled(
                tr!("animator.cloth.fastener.strength", newtons = pull_at(value)),
                dial_slider(
                    desk,
                    dial,
                    slider(value),
                    (
                        tr!("animator.cloth.fastener.weak"),
                        tr!("animator.cloth.fastener.strong"),
                    ),
                    move |studio, value| {
                        studio.set_fastener_strength(&name, Strength::Newtons(pull_at(value)));
                    },
                ),
                None,
            ),
        ));
    }
    column_of(rows).gap(Space::NONE).fill_width().any()
}

fn place_row(desk: Desk<'_>, fastener: &Fastener, place: f32, number: usize) -> Element {
    let dial = Dial::Place(number);
    let name = fastener.name.clone();
    labelled(
        tr!("animator.cloth.fastener.place"),
        dial_slider(
            desk,
            dial,
            slider(desk.cloth_draft(dial).unwrap_or(place)),
            (
                tr!("animator.cloth.fastener.start"),
                tr!("animator.cloth.fastener.end"),
            ),
            move |studio, value| studio.set_fastener_place(&name, value),
        ),
        None,
    )
}

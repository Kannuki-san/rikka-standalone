use rikka_app::prelude::*;
use rikka_effects::{Effect, Family, Kind, Scale};
use rikka_effects_forms::Tuning;
use rikka_video_project::{Channel, Clip, ClipId, EffectSlot, Process, Property};
use rikka_widgets::{column, row};

use super::keys::Keying;
use super::rows::number_row;
use crate::controls::glyph_button;
use crate::editor::{Popup, VideoEditor};
use crate::wording;

const ADD: &str = "video-editor-add-effect";
const GLYPH: f32 = 16.0;
const MENU: f32 = 220.0;
const OFF: f32 = 0.5;
const KNOB_REACH: f32 = 1e6;
const KNOB_DECIMALS: u8 = 3;

pub(crate) fn effects(editor: &VideoEditor, clip: &Clip, keying: Keying, frame: i64) -> impl View {
    let previewed = editor.live().effects(clip.id());
    let stack = previewed.as_deref().unwrap_or(clip.effects());
    let local = clip.local(frame) as f64;
    let mut rows = vec![
        row! {
            text(tr!("video-editor.panel.effects")).label().semibold().grow(1.0);
            glyph_button(MaterialSymbol::ADD, GLYPH)
                .ghost()
                .on_press(|editor: &mut VideoEditor| editor.open_popup(Popup::Effects))
                .tooltip(tr!("video-editor.panel.add_effect"))
                .keyed(ADD);
        }
        .align_items(Align::Center)
        .fill_width()
        .build(),
    ];
    rows.extend(stack.iter().enumerate().map(|(at, slot)| {
        let nth = stack[..at]
            .iter()
            .filter(|earlier| kind(&earlier.effect) == kind(&slot.effect))
            .count();
        card(clip.id(), (at, nth), stack.len(), slot, local, keying)
    }));
    column_of(rows).gap(Space::SNUG).fill_width()
}

fn card(
    clip: ClipId,
    (at, nth): (usize, usize),
    count: usize,
    slot: &EffectSlot,
    local: f64,
    keying: Keying,
) -> Element {
    let (kind, name) = (kind(&slot.effect), wording::process(&slot.effect));
    let enabled = slot.enabled;
    let effect = slot.effect_at(local);
    let tracks = slot.tracks.clone();
    let diamond = move |knob: &str| {
        keying.diamond(
            Property::Effect {
                slot: at,
                knob: knob.to_owned(),
            },
            tracks
                .get(knob)
                .filter(|track| !track.is_empty())
                .map(Channel::Scalar),
        )
    };
    let palette = palette();
    let ink = match enabled {
        true => palette.text,
        false => palette.text.scale_alpha(OFF),
    };
    let held = local_state(true, move |open: bool, set| {
        let folding = container(
            row! {
                twistie(open, GLYPH, palette.text_muted);
                text(name.clone()).color(ink).no_wrap().grow(1.0);
            }
            .gap(Space::TIGHT)
            .align_items(Align::Center)
            .fill_width(),
        )
        .on_press(move || set(!open))
        .focusless()
        .grow(1.0);
        let header = row! {
            checkbox(enabled)
                .control_size(ControlSize::Small)
                .on_toggle(move |editor: &mut VideoEditor, on: bool| editor.enable_effect(at, on));
            folding;
            glyph_button(MaterialSymbol::ARROW_UPWARD, GLYPH)
                .ghost()
                .enabled(at > 0)
                .on_press(move |editor: &mut VideoEditor| editor.move_effect(at, false))
                .tooltip(tr!("video-editor.panel.move_up"));
            glyph_button(MaterialSymbol::ARROW_DOWNWARD, GLYPH)
                .ghost()
                .enabled(at + 1 < count)
                .on_press(move |editor: &mut VideoEditor| editor.move_effect(at, true))
                .tooltip(tr!("video-editor.panel.move_down"));
            glyph_button(MaterialSymbol::CLOSE, GLYPH)
                .ghost()
                .on_press(move |editor: &mut VideoEditor| editor.remove_effect(at))
                .tooltip(tr!("video-editor.panel.remove_effect"));
        }
        .gap(Space::TIGHT)
        .align_items(Align::Center)
        .fill_width();
        container(
            column! {
                            header;
                            collapsible(open.then(|| {
                                container(settings(at, &effect, diamond.clone())).fill_width()
                            }))
            .lead(Space::SNUG)
            .fill_width();
                        }
            .gap(Space::NONE)
            .fill_width(),
        )
        .background(palette.surface_variant)
        .radius(Corner::Item)
        .padding(Space::SNUG)
        .fill_width()
    });
    motion::unfold(("video-editor-effect", clip, nth, kind), held)
}

fn kind(process: &Process) -> Option<Kind> {
    process.effect().map(Effect::kind)
}

fn settings(
    at: usize,
    process: &Process,
    diamond: impl Fn(&str) -> Element + Clone + 'static,
) -> Element {
    let shader = match process {
        Process::Effect(effect) => {
            let tuning = Tuning::new(
                move |editor: &mut VideoEditor, effect: Effect| editor.preview_effect(at, effect),
                move |editor: &mut VideoEditor, effect: Effect| editor.retune_effect(at, effect),
            )
            .adorn(move |knob: &'static str| Some(diamond(knob)));
            return rikka_effects_forms::form(effect, &tuning).any();
        }
        Process::Shader(shader) => shader,
    };
    let rows = shader.knobs.iter().map(|(knob, value)| {
        let (turned, name) = (shader.clone(), knob.clone());
        let turn = move |editor: &mut VideoEditor, value: f32| {
            let mut process = Process::from(turned.clone());
            process.set(&name, value);
            editor.retune_effect(at, process);
        };
        number_row(
            Label::from(knob.as_str()),
            *value,
            Scale::new(-KNOB_REACH..=KNOB_REACH).decimals(KNOB_DECIMALS),
            turn,
            Some(diamond(knob)),
        )
    });
    column_of(rows.collect::<Vec<Element>>())
        .gap(Space::SNUG)
        .fill_width()
        .any()
}

pub(crate) fn adding() -> Element {
    let families = Family::ALL.map(|family| {
        menu_item(family.name()).items(family.kinds().map(|kind| {
            menu_item(kind.name()).on_press(move |editor: &mut VideoEditor| editor.add_effect(kind))
        }))
    });
    menu()
        .items(families)
        .width(MENU)
        .on_activate(|editor: &mut VideoEditor, _: usize| editor.close_popup())
        .on_dismiss(VideoEditor::close_popup)
        .build()
        .keyed("video-editor-effect-menu")
        .anchored(Anchor::new(ADD, AnchorEdge::BelowEnd))
}

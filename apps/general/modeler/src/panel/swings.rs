use modeler_trial::Act;
use rikka_app::prelude::*;
use rikka_model::rk3d::Purpose;
use rikka_rk3d::{Swing, SwingKind, Weave};
use rikka_ui::hash_of;
use rikka_widgets::{column, row};
use serde_json::json;

use crate::modeler::Modeler;
use crate::swaying::{Dial, End, SwingPlace};

const STRONGEST_WIND: f32 = 12.0;
const MOST_FINDINGS: usize = 8;
const CHOICE: f32 = 150.0;
const PURPOSES: [Purpose; 3] = [Purpose::View, Purpose::Vrm, Purpose::Mmd];
const WEAVES: [Weave; 3] = [Weave::Loose, Weave::Open, Weave::Loop];
const ACTS: [MaterialSymbol; 6] = [
    MaterialSymbol::MAN,
    MaterialSymbol::DIRECTIONS_WALK,
    MaterialSymbol::ROTATE_RIGHT,
    MaterialSymbol::ARROW_UPWARD,
    MaterialSymbol::FACE,
    MaterialSymbol::ARROW_DOWNWARD,
];

fn told(name: &str) -> Label {
    Label::from(rikka_i18n::translate(&format!("modeler.swing.{name}")).unwrap_or_default())
}

fn caption(label: Label) -> Element {
    text(label).caption().muted().no_wrap().any()
}

fn line(label: Label, control: impl View) -> Element {
    row! {
        caption(label);
        spacer().grow(1.0);
        control;
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
    .any()
}

fn card(lines: Vec<Element>) -> Element {
    container(column_of(lines).gap(Space::SNUG).fill_width())
        .padding(Space::SNUG)
        .radius(Corner::Panel)
        .background(palette().background)
        .fill_width()
        .any()
}

/// What the figure does while it swings, and how it is looked at.
fn tryout(modeler: &Modeler) -> Element {
    let desk = &modeler.swing;
    let at = Act::ALL.iter().position(|act| *act == desk.act);
    let shown = PURPOSES.iter().position(|purpose| *purpose == desk.purpose);
    let (symbol, label) = match desk.is_playing {
        true => (MaterialSymbol::PAUSE, tr!("modeler.swing.pause")),
        false => (MaterialSymbol::PLAY_ARROW, tr!("modeler.swing.play")),
    };
    let mut lines = vec![
        segmented(at.unwrap_or(0))
            .segments(Act::ALL.map(|act| told(act.name())))
            .glyphs(ACTS)
            .focusless()
            .control_size(ControlSize::Small)
            .on_select(|modeler: &mut Modeler, at: usize| {
                modeler.change_desk(|desk| {
                    desk.act = Act::ALL[at];
                    desk.is_playing = true;
                });
            })
            .fill_width()
            .any(),
        row! {
            button(icon(symbol))
                .small()
                .icon_only()
                .focusless()
                .on_press(|modeler: &mut Modeler| {
                    modeler.change_desk(|desk| desk.is_playing = !desk.is_playing);
                })
                .tooltip(label);
            button(icon(MaterialSymbol::REPLAY))
                .ghost()
                .small()
                .icon_only()
                .focusless()
                .on_press(|modeler: &mut Modeler| {
                    modeler.scene.lock().restart();
                    request_frame();
                })
                .tooltip(tr!("modeler.swing.restart"));
            spacer().grow(1.0);
            caption(tr!("modeler.swing.guides"));
            switch(desk.shows_guides)
                .control_size(ControlSize::Small)
                .on_toggle(|modeler: &mut Modeler, on: bool| {
                    modeler.change_desk(|desk| desk.shows_guides = on);
                });
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width()
        .any(),
        line(
            tr!("modeler.swing.breeze"),
            slider(desk.wind)
                .range(0.0..=STRONGEST_WIND)
                .on_change(|modeler: &mut Modeler, value: f32| {
                    modeler.change_desk(|desk| desk.wind = value);
                })
                .width(CHOICE),
        ),
        line(
            tr!("modeler.swing.shown_for"),
            segmented(shown.unwrap_or(0))
                .segments(["Rikka", "VRM", "MMD"].map(Label::from))
                .focusless()
                .control_size(ControlSize::Small)
                .on_select(|modeler: &mut Modeler, at: usize| modeler.show_for(PURPOSES[at])),
        ),
        text(tr!("modeler.swing.hint")).caption().muted().any(),
    ];
    let trouble = modeler.scene.lock().trouble().map(str::to_owned);
    lines.extend(trouble.map(|reason| {
        text(tr!("modeler.failed", reason = reason.as_str()))
            .caption()
            .color(palette().danger)
            .any()
    }));
    card(lines)
}

fn dial(swing: &Swing, dial: Dial, end: End, label: Label) -> Element {
    let range = dial.range();
    let value = dial.value(swing, end);
    let shown = dial.shown(value);
    column! {
        row! {
            caption(label);
            spacer().grow(1.0);
            text(shown).caption().tabular();
        }
        .align_items(Align::Center)
        .fill_width();
        slider(value.clamp(*range.start(), *range.end()))
            .range(range)
            .on_change(move |modeler: &mut Modeler, value: f32| {
                modeler.turn_dial(dial, end, value);
            })
            .on_commit(move |modeler: &mut Modeler, value: f32| {
                modeler.keep_dial(dial, end, value);
            })
            .fill_width();
    }
    .fill_width()
    .build()
    .keyed((dial, end))
}

fn dials(modeler: &Modeler, swing: &Swing, chosen: &[Dial]) -> Vec<Element> {
    chosen
        .iter()
        .flat_map(|&one| {
            let name = told(one.field());
            match modeler.swing.is_parted {
                false => vec![dial(swing, one, End::Whole, name)],
                true => vec![
                    dial(
                        swing,
                        one,
                        End::Root,
                        tr!("modeler.swing.at_root", name = name.as_str()),
                    ),
                    dial(
                        swing,
                        one,
                        End::Tip,
                        tr!("modeler.swing.at_tip", name = name.as_str()),
                    ),
                ],
            }
        })
        .collect()
}

fn kind_id(kind: SwingKind) -> String {
    let id = serde_json::to_value(kind).ok();
    let id = id.as_ref().and_then(|id| id.as_str());
    id.unwrap_or_default().to_owned()
}

/// The values of the chosen swing.
fn values(modeler: &Modeler, swing: &Swing) -> Element {
    let woven = WEAVES.iter().position(|weave| *weave == swing.weave);
    let kinds = || {
        SwingKind::ALL
            .into_iter()
            .map(|kind| {
                let id = kind_id(kind);
                menu_item(told(&id)).on_press(move |modeler: &mut Modeler| {
                    modeler.set_swing("like", json!(id));
                })
            })
            .collect::<Vec<MenuItem>>()
    };
    let head = row! {
        text(swing.name.clone()).label().no_wrap().shrink(1.0);
        spacer().grow(1.0);
        menu_button(text(tr!("modeler.swing.like")), kinds);
        button(icon(MaterialSymbol::DELETE))
            .ghost()
            .small()
            .icon_only()
            .focusless()
            .on_press(Modeler::remove_swing)
            .tooltip(tr!("modeler.swing.remove"));
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width();
    let mut lines = vec![head.any()];
    lines.push(line(
        tr!("modeler.swing.parted"),
        switch(modeler.swing.is_parted)
            .control_size(ControlSize::Small)
            .on_toggle(|modeler: &mut Modeler, on: bool| modeler.swing.is_parted = on),
    ));
    lines.extend(dials(modeler, swing, &Dial::FIRST));
    if swing.strands.len() > 1 {
        lines.push(line(
            tr!("modeler.swing.weave"),
            segmented(woven.unwrap_or(0))
                .segments(["loose", "open", "loop"].map(told))
                .focusless()
                .control_size(ControlSize::Small)
                .on_select(|modeler: &mut Modeler, at: usize| {
                    modeler.set_swing("weave", json!(WEAVES[at]));
                }),
        ));
    }
    lines.push(line(
        tr!("modeler.swing.meets"),
        switch(swing.meets_swings)
            .control_size(ControlSize::Small)
            .on_toggle(|modeler: &mut Modeler, on: bool| {
                modeler.set_swing("meets", json!(on));
            }),
    ));
    lines.push(line(
        tr!("modeler.swing.more"),
        switch(modeler.swing.shows_more)
            .control_size(ControlSize::Small)
            .on_toggle(|modeler: &mut Modeler, on: bool| modeler.swing.shows_more = on),
    ));
    let more = modeler.swing.shows_more.then(|| {
        column_of(dials(modeler, swing, &Dial::MORE))
            .gap(Space::SNUG)
            .fill_width()
    });
    lines.push(collapsible(more).fill_width().any());
    card(lines)
}

fn entry(place: SwingPlace, swing: &Swing, is_chosen: bool) -> Element {
    let ink = match is_chosen {
        true => palette().accent,
        false => palette().text,
    };
    let key = hash_of(place.0.element(place.1.clone()).to_string());
    let bones: usize = swing.strands.iter().map(Vec::len).sum();
    container(
        row! {
            text(swing.name.clone()).no_wrap().color(ink).shrink(1.0);
            spacer().grow(1.0);
            caption(tr!("modeler.swing.size", strands = swing.strands.len(), bones = bones));
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width(),
    )
    .padding(Inset::xy(Space::SNUG, Space::TIGHT))
    .radius(Corner::Item)
    .on_press(move |modeler: &mut Modeler| modeler.choose_swing(place.clone()))
    .focusless()
    .fill_width()
    .build()
    .keyed(key)
}

/// Ways to let more bones swing and to give them something to bounce off.
fn making(modeler: &Modeler) -> Element {
    let idle = modeler.idle_bones();
    let has_idle = idle.as_ref().is_some_and(|(_, bones)| !bones.is_empty());
    let items = move || {
        let Some((place, bones)) = &idle else {
            return Vec::new();
        };
        let all: Vec<_> = bones.iter().map(|(key, _)| key.clone()).collect();
        let whole = place.clone();
        let mut items = vec![
            menu_item(tr!("modeler.swing.every_row"))
                .on_press(move |modeler: &mut Modeler| modeler.add_swing(&whole, &all)),
        ];
        items.extend(bones.iter().map(|(key, name)| {
            let (place, key) = (place.clone(), key.clone());
            menu_item(Label::from(name.as_str())).on_press(move |modeler: &mut Modeler| {
                modeler.add_swing(&place, std::slice::from_ref(&key));
            })
        }));
        items
    };
    column! {
        menu_button(text(tr!("modeler.swing.add")), items).enabled(has_idle);
        button(text(tr!("modeler.swing.fill_body")))
            .small()
            .on_press(Modeler::fill_body);
    }
    .gap(Space::SNUG)
    .fill_width()
    .any()
}

/// Where swinging parts sink in while the figure moves.
fn checked(modeler: &Modeler) -> Element {
    let desk = &modeler.swing;
    let mut lines = vec![
        button(text(match desk.is_checking {
            true => tr!("modeler.swing.checking"),
            false => tr!("modeler.swing.check"),
        }))
        .small()
        .enabled(!desk.is_checking)
        .on_press(Modeler::check_swings)
        .fill_width()
        .any(),
    ];
    let findings = desk.findings.as_ref().map(|findings| {
        let rows = findings.iter().take(MOST_FINDINGS).map(|finding| {
            let poses = finding.poses.iter().map(|pose| match pose.as_str() {
                "rest" => tr!("modeler.pose.rest").to_string(),
                act => told(act).to_string(),
            });
            column! {
                text(finding.place.clone()).caption().no_wrap();
                text(finding.what.clone()).caption().muted();
                text(poses.collect::<Vec<_>>().join(" · ")).caption().muted();
            }
            .fill_width()
            .any()
        });
        let mut rows: Vec<Element> = rows.collect();
        if rows.is_empty() {
            rows.push(caption(tr!("modeler.swing.clear")));
        }
        column_of(rows).gap(Space::SNUG).fill_width()
    });
    lines.push(collapsible(findings).fill_width().any());
    card(lines)
}

/// Tries out how the model swings, and tunes it meanwhile.
pub(crate) fn panel(modeler: &Modeler) -> impl View {
    let chosen = modeler.chosen_swing();
    let mut cards = vec![tryout(modeler), making(modeler)];
    let entries: Vec<Element> = modeler
        .swings()
        .into_iter()
        .map(|(place, swing)| {
            let is_chosen = chosen.as_ref().is_some_and(|(held, _)| *held == place);
            entry(place, swing, is_chosen)
        })
        .collect();
    match entries.is_empty() {
        true => cards.push(caption(tr!("modeler.swing.none"))),
        false => cards.push(column_of(entries).fill_width().any()),
    }
    if let Some((_, swing)) = &chosen {
        cards.push(values(modeler, swing));
        cards.push(checked(modeler));
    }
    scrollable(
        column_of(cards)
            .gap(Space::SNUG)
            .padding(Space::SNUG)
            .fill_width(),
    )
    .fill()
}

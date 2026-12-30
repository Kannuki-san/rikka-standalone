use rikka_physics_trial::{Act, Aids, RigSource, Trial, Wind};
use rikka_ui::{
    Align, Corner, Element, Label, MaterialSymbol, Pin, Space, Styled, TextStyled, View, motion,
    palette, text, tr,
};
use rikka_widgets::{
    ControlSize, button, column_of, container, icon, row, segmented, slider, spacer, switch,
};

use crate::figure::Figure;
use crate::figure::tried::Fastened;
use crate::view::FileView;

const CARD: f32 = 300.0;
const DIAL: f32 = 150.0;
const INSET: f32 = 12.0;
const STRONGEST_WIND: f32 = 12.0;
const TURBULENCE: f32 = 0.4;
const MOST_GRAVITY: f32 = 2.0;
const ACTS: [MaterialSymbol; 8] = [
    MaterialSymbol::MAN,
    MaterialSymbol::DIRECTIONS_WALK,
    MaterialSymbol::ROTATE_RIGHT,
    MaterialSymbol::ARROW_UPWARD,
    MaterialSymbol::FACE,
    MaterialSymbol::ARROW_DOWNWARD,
    MaterialSymbol::EMOJI_PEOPLE,
    MaterialSymbol::CHAIR,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Course {
    Own,
    Act(Act),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tryout {
    pub(crate) course: Course,
    pub(crate) is_playing: bool,
    pub(crate) wind: f32,
    pub(crate) gravity: f32,
    pub(crate) aids: Aids,
    pub(crate) shows_edges: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Abilities {
    has_legs: bool,
    swings: bool,
    is_guessed: bool,
}

impl Abilities {
    pub(crate) fn of(trial: &Trial) -> Abilities {
        let source = trial.rig().source();
        Abilities {
            has_legs: trial.has_legs(),
            swings: source != RigSource::Empty,
            is_guessed: source == RigSource::Guess,
        }
    }
}

impl Tryout {
    pub(crate) fn new(is_animated: bool) -> Tryout {
        Tryout {
            course: match is_animated {
                true => Course::Own,
                false => Course::Act(Act::Stand),
            },
            is_playing: true,
            wind: 0.0,
            gravity: 1.0,
            aids: Aids::default(),
            shows_edges: false,
        }
    }

    pub(crate) fn blowing(&self) -> Wind {
        Wind {
            speed: self.wind,
            turbulence: TURBULENCE,
            ..Wind::CALM
        }
    }
}

fn change(set: impl FnOnce(&mut Tryout)) -> impl FnOnce(&mut Figure) -> bool {
    move |figure| {
        figure.change_tryout(set);
        true
    }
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

fn toggle(label: Label, on: bool, set: fn(&mut Tryout, bool)) -> Element {
    line(
        label,
        switch(on).control_size(ControlSize::Small).on_toggle(
            move |view: &mut FileView, on: bool| {
                view.on_figure(change(move |tryout| set(tryout, on)));
            },
        ),
    )
}

fn dial(label: Label, value: f32, most: f32, set: fn(&mut Tryout, f32)) -> Element {
    line(
        label,
        slider(value)
            .range(0.0..=most)
            .on_change(move |view: &mut FileView, value: f32| {
                view.on_figure(change(move |tryout| set(tryout, value)));
            })
            .width(DIAL),
    )
}

fn act_name(act: Act) -> Label {
    match act {
        Act::Stand => tr!("file-view.tryout.act.stand"),
        Act::Walk => tr!("file-view.tryout.act.walk"),
        Act::Turn => tr!("file-view.tryout.act.turn"),
        Act::Jump => tr!("file-view.tryout.act.jump"),
        Act::ShakeHead => tr!("file-view.tryout.act.shake_head"),
        Act::Crouch => tr!("file-view.tryout.act.crouch"),
        Act::RaiseArms => tr!("file-view.tryout.act.raise_arms"),
        Act::Sit => tr!("file-view.tryout.act.sit"),
    }
}

fn courses(tryout: &Tryout, is_animated: bool) -> Element {
    let own = is_animated.then_some(Course::Own);
    let courses: Vec<Course> = own.into_iter().chain(Act::ALL.map(Course::Act)).collect();
    let at = courses.iter().position(|course| *course == tryout.course);
    let names = courses.iter().map(|course| match course {
        Course::Own => tr!("file-view.figure.animation"),
        Course::Act(act) => act_name(*act),
    });
    let names: Vec<Label> = names.collect();
    let glyphs = own.map(|_| MaterialSymbol::ANIMATION);
    let glyphs = glyphs.into_iter().chain(ACTS);
    segmented(at.unwrap_or(0))
        .segments(names)
        .glyphs(glyphs)
        .focusless()
        .control_size(ControlSize::Small)
        .on_select(move |view: &mut FileView, at: usize| {
            let course = courses[at];
            view.on_figure(change(move |tryout| {
                tryout.course = course;
                tryout.is_playing = true;
            }));
        })
        .fill_width()
        .any()
}

fn playing(tryout: &Tryout) -> Element {
    let (symbol, label) = match tryout.is_playing {
        true => (MaterialSymbol::PAUSE, tr!("file-view.tryout.pause")),
        false => (MaterialSymbol::PLAY_ARROW, tr!("file-view.tryout.play")),
    };
    row! {
        button(icon(symbol))
            .small()
            .icon_only()
            .focusless()
            .on_press(|view: &mut FileView| {
                view.play_pause();
            })
            .tooltip(label);
        button(icon(MaterialSymbol::REPLAY))
            .ghost()
            .small()
            .icon_only()
            .focusless()
            .on_press(|view: &mut FileView| {
                view.on_figure(|figure| {
                    figure.restart_tryout();
                    true
                });
            })
            .tooltip(tr!("file-view.tryout.restart"));
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .any()
}

fn fastening(fastener: &Fastened) -> Element {
    let name = fastener.name.clone();
    line(
        Label::from(fastener.title.as_str()),
        switch(fastener.is_closed)
            .control_size(ControlSize::Small)
            .on_toggle(move |view: &mut FileView, on: bool| {
                view.on_figure(|figure| {
                    figure.fasten(&name, on);
                    true
                });
            }),
    )
}

pub(crate) fn card(
    tryout: &Tryout,
    abilities: Option<Abilities>,
    fasteners: &[Fastened],
    is_animated: bool,
    trouble: Option<&str>,
) -> Element {
    let mut lines = Vec::new();
    let has_legs = abilities.is_some_and(|abilities| abilities.has_legs);
    let swings = abilities.is_some_and(|abilities| abilities.swings);
    if has_legs {
        lines.push(courses(tryout, is_animated));
    }
    if has_legs || swings {
        lines.push(playing(tryout));
    }
    if swings {
        lines.push(dial(
            tr!("file-view.tryout.wind"),
            tryout.wind,
            STRONGEST_WIND,
            |tryout, wind| tryout.wind = wind,
        ));
        lines.push(dial(
            tr!("file-view.tryout.gravity"),
            tryout.gravity,
            MOST_GRAVITY,
            |tryout, gravity| tryout.gravity = gravity,
        ));
        lines.push(toggle(
            tr!("file-view.tryout.shapes"),
            tryout.aids.shapes,
            |tryout, on| tryout.aids.shapes = on,
        ));
    }
    lines.extend(
        fasteners
            .iter()
            .map(|fastener| motion::unfold(fastener.name.clone(), fastening(fastener))),
    );
    lines.push(toggle(
        tr!("file-view.tryout.bones"),
        tryout.aids.bones,
        |tryout, on| tryout.aids.bones = on,
    ));
    lines.push(toggle(
        tr!("file-view.tryout.edges"),
        tryout.shows_edges,
        |tryout, on| tryout.shows_edges = on,
    ));
    let hint = match abilities {
        None if trouble.is_some() => None,
        None => Some(tr!("file-view.tryout.preparing")),
        Some(Abilities { swings: false, .. }) => Some(tr!("file-view.tryout.stiff")),
        Some(Abilities {
            is_guessed: true, ..
        }) => Some(tr!("file-view.tryout.guessed")),
        Some(_) => Some(tr!("file-view.tryout.hint")),
    };
    lines.extend(hint.map(|hint| text(hint).caption().muted().any()));
    lines.extend(trouble.map(|reason| {
        let reason = tr!("file-view.tryout.failed", reason = reason);
        text(reason).caption().color(palette().danger).any()
    }));
    container(column_of(lines).gap(Space::SNUG).fill_width())
        .surface()
        .radius(Corner::Panel)
        .padding(Space::NORMAL)
        .width(CARD)
        .pinned(Pin::TopEnd, INSET, INSET)
        .any()
        .keyed("tryout")
        .transition(motion::emerge())
}

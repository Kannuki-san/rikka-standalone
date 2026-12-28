use jiff::tz::TimeZone;
use rikka_dirs::passwd::Entry;
use rikka_power::Action;
use rikka_types::Size;
use rikka_ui::{
    Align, Counting, Element, Inset, Justify, Label, Length, MaterialSymbol, Motion, Space, Styled,
    TextStyled, View, motion, text, tr,
};
use rikka_widgets::{
    ControlSize, Live, button, column, column_of, icon, live_observed, row, spacer, spinner,
    text_field,
};
use shell_feeds::{dates, power_symbol};
use shell_kit::{Period, scrim};

use crate::backdrop::Backdrop;
use crate::gate::{Gate, Notice, PamQuestion};
use crate::guard::Guard;
use crate::look::{CLOCK, INK, disc, display, pill};
use crate::{playing, today};

const DAY: &str = "%A, %-d %B";

const CAPS: &str = "lock.caps";
const CHECKING: &str = "lock.checking";
const LAYOUT: &str = "lock.layout";
const SENDING: &str = "lock.sending";

const TOP: f32 = 0.11;
const BETWEEN: f32 = 0.14;

const CLOCK_OF_HEIGHT: f32 = 0.163;
const CLOCK_OF_WIDTH: f32 = 0.24;
const CLOCK_LINE: f32 = 1.06;
const CLOCK_TRACKING: f32 = -0.02;

const FACE: f32 = 108.0;
const INITIAL: f32 = 0.42;
const NAME: f32 = 20.0;
const FIELD_WIDTH: f32 = 300.0;
const FIELD_HEIGHT: f32 = 48.0;
const FIELD_TEXT: f32 = 16.0;
const SUBMIT: f32 = 20.0;
const NOTE: f32 = 14.0;
const NOTE_HEIGHT: f32 = 28.0;

const POWER_ICON: f32 = 24.0;

const SHAKE: f32 = 18.0;

pub(crate) fn view(guard: &Guard) -> Element {
    let backdrop = Backdrop {
        picture: guard.media().map(|media| media.picture()),
    };
    let scene = column_of([backdrop.build(), content(guard)])
        .width(Length::FILL)
        .height(Length::FILL);
    scrim(scene, Guard::pressed).build()
}

fn content(guard: &Guard) -> Element {
    column! {
        spacer().height(Length::portion(TOP));
        clock(guard);
        spacer().height(Length::portion(BETWEEN));
        sign_in(guard, guard.gate());
        spacer().grow(1.0);
        footer(guard);
    }
    .align_items(Align::Center)
    .padding(Space::WIDE)
    .width(Length::FILL)
    .height(Length::FILL)
    .position(0.0, 0.0)
    .build()
}

fn clock(guard: &Guard) -> Element {
    let now = guard
        .wall()
        .now(Period::Minute)
        .to_zoned_datetime(TimeZone::system());
    let day = now.strftime(DAY).to_string();
    let size = clock_size(guard.screen_size());
    column! {
        display(dates::time(now.hour(), now.minute()), size)
            .line_height(size * CLOCK_LINE)
            .tracking(CLOCK_TRACKING)
            .color(CLOCK)
            .odometer(Counting::Up);
        today::line(day, guard.glance());
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .build()
}

fn clock_size(screen: Size) -> f32 {
    (screen.height * CLOCK_OF_HEIGHT).min(screen.width * CLOCK_OF_WIDTH)
}

fn sign_in(guard: &Guard, gate: &Gate) -> Element {
    column! {
        face(guard, gate);
        if let Some(account) = gate.account() {
            display(account.display_name(), NAME);
        }
        field(guard, gate);
        notes(guard, gate);
    }
    .gap(Space::ROOMY)
    .align_items(Align::Center)
    .build()
}

fn face(guard: &Guard, gate: &Gate) -> Element {
    let initial = gate.account().map(Entry::initial).unwrap_or_default();
    disc(guard.face(), display(initial, FACE * INITIAL), FACE)
}

fn field(guard: &Guard, gate: &Gate) -> Element {
    let question = gate.question();
    let typing = text_field(gate.typed())
        .plain(true)
        .centered()
        .secret(!question.as_ref().is_some_and(|question| question.echo))
        .font_size(FIELD_TEXT)
        .placeholder(placeholder(question.as_ref()))
        .placeholder_color(INK)
        .caret_color(INK)
        .autofocus(true)
        .claims_focus(true)
        .on_submit(Guard::submit)
        .on_key(Guard::key)
        .grow(1.0)
        .foreground(INK)
        .keyed(("lock.field", guard.focus()));
    let shake = match guard.is_shaking() {
        true => SHAKE,
        false => 0.0,
    };
    let side = Length::px(ControlSize::Small.height());
    pill(
        row! {
            spacer().width(side);
            typing;
            sending(gate).width(side);
        }
        .align_items(Align::Center)
        .fill(),
        FIELD_HEIGHT,
    )
    .padding(Inset::xy(Space::SNUG.px(), 0.0))
    .width(Length::px(FIELD_WIDTH))
    .offset(shake, 0.0)
    .animate(Motion::from(motion::SHAKE))
}

fn sending(gate: &Gate) -> Live {
    let gate = gate.clone();
    live_observed(move || {
        let shown = match (gate.is_checking(), gate.typed().is_empty()) {
            (true, _) => Some(motion::mark(
                CHECKING,
                spinner().extent(Length::px(SUBMIT)).color(INK),
            )),
            (false, false) => Some(motion::mark(
                SENDING,
                button(icon(MaterialSymbol::ARROW_FORWARD).extent(Length::px(SUBMIT)))
                    .icon_only()
                    .ghost()
                    .focusless()
                    .control_size(ControlSize::Small)
                    .ink(INK)
                    .on_press(Guard::submit),
            )),
            (false, true) => None,
        };
        column! { shown; }.align_items(Align::Center).fill_width()
    })
}

fn placeholder(question: Option<&PamQuestion>) -> Label {
    let label = question
        .map(|question| question.text.trim().trim_end_matches([':', '：']).trim())
        .filter(|label| !label.is_empty());
    match label {
        Some(label) => Label::from(label.to_owned()),
        None => tr!("shell.lock.password"),
    }
}

fn notes(guard: &Guard, gate: &Gate) -> Element {
    let typing = guard.keyboard().typing();
    let layout = typing
        .has_multiple_layouts()
        .then(|| typing.layout.clone())
        .flatten();
    let notice = gate.notice().map(|notice| match notice {
        Notice::Refused => (MaterialSymbol::ERROR, tr!("shell.lock.refused")),
        Notice::Said { error: true, text } => (MaterialSymbol::ERROR, Label::from(text)),
        Notice::Said { error: false, text } => (MaterialSymbol::INFO, Label::from(text)),
        Notice::Broken => (MaterialSymbol::ERROR, tr!("shell.lock.broken")),
    });
    column! {
        if let Some((symbol, label)) = notice {
            motion::unfold(label.as_str().to_owned(), note(symbol, label));
        }
        if typing.caps_lock {
            motion::unfold(
                CAPS,
                note(MaterialSymbol::KEYBOARD_CAPSLOCK, tr!("shell.lock.caps-lock")),
            );
        }
        if let Some(layout) = layout {
            motion::unfold(
                (LAYOUT, layout.clone()),
                note(MaterialSymbol::KEYBOARD, Label::from(layout)),
            );
        }
    }
    .gap(Space::TIGHT)
    .align_items(Align::Center)
    .build()
}

fn note(symbol: MaterialSymbol, label: Label) -> Element {
    pill(
        row! {
            icon(symbol).extent(Length::px(NOTE + 2.0)).color(INK);
            text(label).text_size(NOTE).semibold().color(INK).no_wrap();
        }
        .gap(Space::TIGHT)
        .align_items(Align::Center),
        NOTE_HEIGHT,
    )
    .padding(Inset::xy(Space::NORMAL.px(), 0.0))
    .center()
    .build()
}

fn footer(guard: &Guard) -> Element {
    let side = || Length::px(0.0);
    row! {
        spacer().width(side()).grow(1.0);
        playing::pill(guard.glance());
        row! {
            for action in Action::ALL.into_iter().filter(|action| guard.offers(*action)) {
                power(action);
            }
        }
        .gap(Space::SNUG)
        .justify(Justify::End)
        .width(side())
        .grow(1.0);
    }
    .align_items(Align::Center)
    .min_height(Length::px(playing::HEIGHT))
    .fill_width()
    .build()
}

fn power(action: Action) -> Element {
    let label = match action {
        Action::PowerOff => tr!("shell.lock.power-off"),
        Action::Reboot => tr!("shell.lock.reboot"),
        Action::Suspend => tr!("shell.lock.suspend"),
    };
    button(
        icon(power_symbol(action))
            .extent(Length::px(POWER_ICON))
            .filled(),
    )
    .icon_only()
    .ghost()
    .control_size(ControlSize::Large)
    .ink(INK)
    .on_press(move |guard: &mut Guard| guard.ask(action))
    .tooltip(label)
}

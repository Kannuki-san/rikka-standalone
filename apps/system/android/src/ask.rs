use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;

use rikka_android_session::{Choice, Purpose, Question};
use rikka_app::prelude::*;
use rikka_app::quit;
use rikka_ui::Element;
use rikka_widgets::{column, row};

use crate::page::{action, choices, emblem, page};

const PICTURE: f32 = 32.0;
const LEAST_HEIGHT: f32 = 320.0;
const AROUND_CHOICES: f32 = 200.0;
const CHOICE_HEIGHT: f32 = 48.0;
const MOST_CHOICES: usize = 8;
const APP_PICTURE: f32 = 44.0;

#[derive(State)]
pub(crate) struct Asker {
    #[untracked]
    question: Question,
}

impl Asker {
    pub(crate) fn new(question: Question) -> Self {
        Self { question }
    }

    fn answer(picked: &[usize]) {
        let printed = serde_json::to_vec(picked)
            .map_err(std::io::Error::from)
            .and_then(|answer| std::io::stdout().write_all(&answer));
        if let Err(error) = printed {
            tracing::error!(%error, "failed to answer");
        }
        quit();
    }

    fn allow(&mut self) {
        let count = match &self.question {
            Question::Permissions { permissions, .. } => permissions.len(),
            _ => 1,
        };
        Self::answer(&Vec::from_iter(0..count));
    }

    fn turn_away(&mut self) {
        Self::answer(&[]);
    }
}

pub(crate) fn height(question: &Question) -> f32 {
    match question {
        Question::Choice { choices, .. } => LEAST_HEIGHT
            .max(AROUND_CHOICES + CHOICE_HEIGHT * choices.len().min(MOST_CHOICES) as f32),
        _ => LEAST_HEIGHT,
    }
}

fn picture(file: Option<&Path>, size: f32) -> Option<Element> {
    let size = Length::px(size);
    file.map(|file| {
        image(ImageSource::file(Arc::from(file)))
            .fit(ImageFit::Contain)
            .size(size, size)
            .any()
    })
}

pub(crate) fn view(asker: &Asker) -> impl View {
    let content = match &asker.question {
        Question::Permissions {
            app,
            icon,
            permissions,
        } => ask_permission(app, icon.as_deref(), permissions),
        Question::Install {
            app,
            version,
            by,
            is_update,
        } => ask_install(app, version.as_deref(), by, *is_update),
        Question::Uninstall { app, icon } => ask_uninstall(app, icon.as_deref()),
        Question::Account { app, icon, account } => ask_account(app, icon.as_deref(), account),
        Question::Choice { purpose, choices } => ask_choice(*purpose, choices),
    };
    container(content).padding(Inset::all(Space::WIDE)).fill()
}

fn ask_permission(app: &str, icon: Option<&Path>, permissions: &[String]) -> Element {
    let body = column! {
        for permission in permissions {
            row! {
                rikka_widgets::icon(MaterialSymbol::CHECK).color(palette().accent);
                text(permission.clone()).label().grow(1.0);
            }
            .gap(Space::SNUG)
            .align_items(Align::Center)
            .fill_width();
        }
        text(tr!("android.ask.body")).caption().muted().fill_width();
    }
    .gap(Space::SNUG)
    .fill_width();
    page(
        picture(icon, APP_PICTURE)
            .or_else(|| emblem(MaterialSymbol::SHIELD_QUESTION, palette().accent)),
        tr!("android.ask.title", name = app),
        body,
        choices(
            tr!("android.action.deny"),
            Asker::turn_away,
            action(
                MaterialSymbol::CHECK,
                tr!("android.action.allow"),
                Asker::allow,
            ),
        ),
    )
}

fn ask_install(app: &str, version: Option<&str>, by: &str, is_update: bool) -> Element {
    let (heading, accept) = match is_update {
        true => (
            tr!("android.app.update", name = app),
            tr!("android.action.update"),
        ),
        false => (
            tr!("android.app.install", name = app),
            tr!("android.action.install"),
        ),
    };
    let body = column! {
        if let Some(version) = version {
            text(tr!("android.app.version", version = version)).label().fill_width();
        }
        text(tr!("android.ask.by", name = by)).caption().muted().fill_width();
    }
    .gap(Space::SNUG)
    .fill_width();
    page(
        emblem(MaterialSymbol::ANDROID, palette().accent),
        heading,
        body,
        choices(
            tr!("android.action.cancel"),
            Asker::turn_away,
            action(MaterialSymbol::INSTALL_DESKTOP, accept, Asker::allow),
        ),
    )
}

fn ask_uninstall(app: &str, icon: Option<&Path>) -> Element {
    page(
        picture(icon, APP_PICTURE).or_else(|| emblem(MaterialSymbol::DELETE, palette().danger)),
        tr!("android.ask.uninstall", name = app),
        text(tr!("android.ask.uninstall-body")).label().fill_width(),
        choices(
            tr!("android.action.cancel"),
            Asker::turn_away,
            action(
                MaterialSymbol::DELETE,
                tr!("android.action.uninstall"),
                Asker::allow,
            ),
        ),
    )
}

fn ask_account(app: &str, icon: Option<&Path>, account: &str) -> Element {
    page(
        picture(icon, APP_PICTURE)
            .or_else(|| emblem(MaterialSymbol::ACCOUNT_CIRCLE, palette().accent)),
        tr!("android.ask.account", name = app),
        text(account.to_owned()).label().fill_width(),
        choices(
            tr!("android.action.deny"),
            Asker::turn_away,
            action(
                MaterialSymbol::CHECK,
                tr!("android.action.allow"),
                Asker::allow,
            ),
        ),
    )
}

fn symbol(symbol: MaterialSymbol) -> Element {
    rikka_widgets::icon(symbol)
        .extent(Length::px(PICTURE))
        .color(palette().accent)
        .any()
}

fn describe(choice: &Choice) -> (Option<Element>, Label) {
    match choice {
        Choice::App { label, icon } => (picture(icon.as_deref(), PICTURE), label.clone().into()),
        Choice::Desktop => (
            Some(symbol(MaterialSymbol::OPEN_IN_NEW)),
            tr!("android.choice.desktop"),
        ),
        Choice::Copy => (
            Some(symbol(MaterialSymbol::CONTENT_COPY)),
            tr!("android.choice.copy"),
        ),
        Choice::Save => (
            Some(symbol(MaterialSymbol::SAVE)),
            tr!("android.choice.save"),
        ),
        Choice::Account { name, icon } => (
            picture(icon.as_deref(), PICTURE)
                .or_else(|| Some(symbol(MaterialSymbol::ACCOUNT_CIRCLE))),
            name.clone().into(),
        ),
        Choice::NewAccount { label, .. } => (
            Some(symbol(MaterialSymbol::PERSON_ADD)),
            tr!("android.choice.new-account", name = label),
        ),
    }
}

fn ask_choice(purpose: Purpose, offered: &[Choice]) -> Element {
    let heading = match purpose {
        Purpose::Open => tr!("android.ask.choose"),
        Purpose::Share => tr!("android.ask.share"),
        Purpose::Account => tr!("android.ask.choose-account"),
    };
    let body = column! {
        for (index, (picture, label)) in offered.iter().map(describe).enumerate() {
            button(
                row! {
                    picture;
                    text(label).label().grow(1.0);
                }
                .gap(Space::NORMAL)
                .align_items(Align::Center)
                .fill_width(),
            )
            .ghost()
            .on_press(move |_: &mut Asker| Asker::answer(&[index]))
            .fill_width();
        }
    }
    .gap(Space::TIGHT)
    .fill_width();
    page(
        None,
        heading,
        scrollable(body).fill(),
        choices(tr!("android.action.cancel"), Asker::turn_away, None),
    )
}

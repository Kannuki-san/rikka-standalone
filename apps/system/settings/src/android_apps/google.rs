use futures_channel::mpsc::unbounded;
use rikka_android_home::{CancelToken, Error, GoogleServices, Home};
use rikka_android_session::{App, Error as SessionError, Session as Android};
use rikka_app::prelude::*;
use rikka_widgets::{column, row};

use super::component::{AndroidApps, Reading};

const ADDING: &str = "android-google-adding";
const ASKING: &str = "android-google-asking";

#[derive(Debug, Default)]
pub(super) struct Google {
    newest: Option<GoogleServices>,
    adding: Option<Adding>,
}

#[derive(Debug)]
struct Adding {
    cancel: CancelToken,
    fraction: Option<f32>,
}

enum Step {
    Downloaded(f32),
    Added(GoogleServices),
    Cancelled,
    Failed(String),
}

fn add(home: Home, cancel: &CancelToken, tell: impl Fn(f32) + Clone + Send + 'static) -> Step {
    let added = GoogleServices::newest()
        .map_err(SessionError::from)
        .and_then(|newest| {
            Android::new(home).add_google_services(&newest, cancel, tell)?;
            Ok(newest)
        });
    match added {
        Ok(newest) => Step::Added(newest),
        Err(SessionError::Home(Error::Cancelled)) => Step::Cancelled,
        Err(error) => Step::Failed(error.to_string()),
    }
}

pub(super) fn is_part(app: &App) -> bool {
    GoogleServices::PACKAGES.contains(&app.package.as_str())
}

fn services(reading: &Reading) -> Option<&App> {
    let mut apps = reading.apps.iter();
    apps.find(|app| app.package == GoogleServices::PACKAGES[0])
}

impl AndroidApps {
    pub(super) fn ask_for_newest_google(&mut self) {
        let is_there = self.reading().and_then(services).is_some();
        if !is_there || self.google.newest.is_some() {
            return;
        }
        spawn_blocking_keyed(
            ASKING,
            GoogleServices::newest,
            |page: &mut AndroidApps, newest: rikka_android_home::Result<GoogleServices>| {
                match newest {
                    Ok(newest) => {
                        motion::reshape();
                        page.google.newest = Some(newest);
                    }
                    Err(error) => tracing::info!(%error, "failed to ask for updates of microG"),
                }
            },
        );
    }

    fn add_google(&mut self) {
        let Some(home) = self.begin() else {
            return;
        };
        motion::reshape();
        let cancel = CancelToken::new();
        self.google.adding = Some(Adding {
            cancel: cancel.clone(),
            fraction: None,
        });
        let (tell, steps) = unbounded();
        stream_keyed(ADDING, steps, AndroidApps::google_goes_on);
        let told = tell.clone();
        spawn_blocking(
            move || {
                let progress = move |fraction| {
                    let _ = told.unbounded_send(Step::Downloaded(fraction));
                };
                let _ = tell.unbounded_send(add(home, &cancel, progress));
            },
            |_: &mut AndroidApps, ()| {},
        );
    }

    fn google_goes_on(&mut self, step: Step) {
        if let (Step::Downloaded(fraction), Some(adding)) = (&step, &mut self.google.adding) {
            adding.fraction = Some(*fraction);
            return;
        }
        motion::reshape();
        self.google.adding = None;
        match step {
            Step::Added(newest) => self.google.newest = Some(newest),
            Step::Failed(reason) => self.fail(reason),
            Step::Cancelled | Step::Downloaded(_) => {}
        }
        self.read();
    }

    fn cancel_google(&mut self) {
        if let Some(adding) = &self.google.adding {
            adding.cancel.cancel();
        }
    }

    fn remove_google(&mut self) {
        self.ask(Android::remove_google_services, |page, ()| page.read());
    }

    fn open_google(&mut self) {
        self.open(GoogleServices::PACKAGES[0].to_owned());
    }
}

fn act(label: Label, act: fn(&mut AndroidApps)) -> Element {
    button(label).secondary().small().on_press(act).any()
}

fn adding(adding: &Adding) -> Element {
    let bar = match adding.fraction {
        Some(fraction) if fraction < 1.0 => progress(fraction).fill_width(),
        _ => progress_indeterminate().fill_width(),
    };
    row! {
        bar.grow(1.0).min_width(0.0);
        act(tr!("settings.android-apps.google.cancel"), AndroidApps::cancel_google);
    }
    .gap(Space::NORMAL)
    .align_items(Align::Center)
    .fill_width()
    .any()
}

fn present(app: &App, newest: Option<&GoogleServices>) -> Element {
    let is_old = newest.is_some_and(|newest| !newest.is_installed(app.version.as_deref()));
    row! {
        text(tr!(
            "settings.android-apps.google.version",
            version = app.version.as_deref().unwrap_or_default()
        ))
        .label()
        .no_wrap()
        .grow(1.0)
        .min_width(0.0);
        if is_old {
            act(tr!("settings.android-apps.google.update"), AndroidApps::add_google);
        }
        act(tr!("settings.android-apps.google.open"), AndroidApps::open_google);
        act(tr!("settings.android-apps.google.remove"), AndroidApps::remove_google);
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
    .any()
}

fn absent() -> Element {
    row! {
        spacer().grow(1.0);
        button(labelled(
            MaterialSymbol::ADD,
            tr!("settings.android-apps.google.add"),
        ))
        .secondary()
        .small()
        .on_press(AndroidApps::add_google);
    }
    .fill_width()
    .any()
}

pub(super) fn google(page: &AndroidApps, reading: &Reading) -> impl View {
    let google = &page.google;
    let standing = match (&google.adding, services(reading)) {
        (Some(going), _) => motion::swap("settings-google-adding", adding(going)),
        (None, Some(app)) => motion::swap(
            "settings-google-present",
            present(app, google.newest.as_ref()),
        ),
        (None, None) => motion::swap("settings-google-absent", absent()),
    };
    section(
        tr!("settings.android-apps.google.title"),
        column! {
            text(tr!("settings.android-apps.google.about")).label().muted().fill_width();
            standing;
        }
        .gap(Space::NORMAL)
        .fill_width(),
    )
}

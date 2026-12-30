use std::mem::discriminant;

use futures_channel::mpsc::unbounded;
use rikka_android_home::{CancelToken, Edition, Error, GoogleServices, Home, Progress, Release};
use rikka_android_session::{Adding as Added, App, Error as SessionError, Session as Android};
use rikka_app::prelude::*;
use rikka_ui::Selection;
use rikka_ui::clipboard::set_text_of;
use rikka_widgets::{column, row};

use super::component::{AndroidApps, Reading};
use crate::notice::notice;

const ADDING: &str = "android-google-adding";
const ASKING: &str = "android-google-asking";
const REGISTRATION: &str = "https://www.google.com/android/uncertified/";

#[derive(Debug, Default)]
pub(super) struct Google {
    newest: Option<GoogleServices>,
    adding: Option<Adding>,
    registration: Option<Registration>,
}

#[derive(Debug)]
struct Adding {
    cancel: CancelToken,
    stage: Stage,
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Preparing(Option<f32>),
    Downloading(f32),
    Installing,
}

#[derive(Debug)]
enum Registration {
    Copied(String),
    TooEarly,
}

enum Step {
    Reached(Stage),
    Added(GoogleServices),
    Cancelled,
    Failed(String),
}

fn add(
    home: Home,
    edition: Edition,
    cancel: &CancelToken,
    tell: impl Fn(Stage) + Clone + Send + 'static,
) -> Step {
    let told = tell.clone();
    let prepare = move |progress: Progress| told(Stage::Preparing(Some(progress.fraction())));
    let added = home
        .install(&Release::pinned(), cancel, prepare)
        .and_then(|_| GoogleServices::newest(edition))
        .map_err(SessionError::from)
        .and_then(|newest| {
            Android::new(home).add_google_services(&newest, cancel, move |added| {
                tell(match added {
                    Added::Downloading(fraction) => Stage::Downloading(fraction),
                    Added::Installing => Stage::Installing,
                });
            })?;
            Ok(newest)
        });
    match added {
        Ok(newest) => Step::Added(newest),
        Err(SessionError::Home(Error::Cancelled)) => Step::Cancelled,
        Err(error) => Step::Failed(error.to_string()),
    }
}

fn services(reading: &Reading) -> Option<(&App, Edition)> {
    let mut apps = reading.apps.iter();
    let app = apps.find(|app| app.package == GoogleServices::SERVICES)?;
    Some((app, app.google?))
}

impl AndroidApps {
    pub(super) fn ask_for_newest_google(&mut self) {
        let edition = self
            .reading()
            .and_then(services)
            .map(|(_, edition)| edition);
        if edition != Some(Edition::MicroG) || self.google.newest.is_some() {
            return;
        }
        spawn_blocking_keyed(
            ASKING,
            || GoogleServices::newest(Edition::MicroG),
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

    fn add_google(&mut self, edition: Edition) {
        let Some(home) = self.begin() else {
            return;
        };
        motion::reshape();
        let cancel = CancelToken::new();
        self.google.registration = None;
        self.google.adding = Some(Adding {
            cancel: cancel.clone(),
            stage: Stage::Preparing(None),
        });
        let (tell, steps) = unbounded();
        stream_keyed(ADDING, steps, AndroidApps::google_goes_on);
        let told = tell.clone();
        spawn_blocking(
            move || {
                let reach = move |stage| {
                    let _ = told.unbounded_send(Step::Reached(stage));
                };
                let _ = tell.unbounded_send(add(home, edition, &cancel, reach));
            },
            |_: &mut AndroidApps, ()| {},
        );
    }

    fn add_play(&mut self) {
        self.add_google(Edition::Google);
    }

    fn add_microg(&mut self) {
        self.add_google(Edition::MicroG);
    }

    fn google_goes_on(&mut self, step: Step) {
        if let (Step::Reached(stage), Some(adding)) = (&step, &mut self.google.adding) {
            if discriminant(&adding.stage) != discriminant(stage) {
                motion::reshape();
            }
            adding.stage = *stage;
            return;
        }
        motion::reshape();
        self.google.adding = None;
        match step {
            Step::Added(newest) => self.google.newest = Some(newest),
            Step::Failed(reason) => self.fail(reason),
            Step::Cancelled | Step::Reached(_) => {}
        }
        self.read();
    }

    fn cancel_google(&mut self) {
        if let Some(adding) = &self.google.adding {
            adding.cancel.cancel();
        }
    }

    fn remove_google(&mut self) {
        self.ask(Android::remove_google_services, |page, ()| {
            motion::reshape();
            page.google = Google::default();
            page.read();
        });
    }

    fn open_services(&mut self) {
        self.open(GoogleServices::SERVICES.to_owned());
    }

    fn open_store(&mut self) {
        self.open(GoogleServices::STORE.to_owned());
    }

    fn register_device(&mut self) {
        self.ask(Android::google_device, |page, device: Option<String>| {
            motion::reshape();
            let Some(device) = device else {
                page.google.registration = Some(Registration::TooEarly);
                return;
            };
            set_text_of(Selection::Clipboard, &device);
            page.google.registration = Some(Registration::Copied(device));
            if let Err(error) = rikka_open::open_link(REGISTRATION) {
                page.fail(error);
            }
        });
    }
}

impl Stage {
    fn label(self) -> &'static str {
        match self {
            Self::Preparing(_) => "settings.android-apps.google.preparing",
            Self::Downloading(_) => "settings.android-apps.google.downloading",
            Self::Installing => "settings.android-apps.google.installing",
        }
    }

    fn fraction(self) -> Option<f32> {
        match self {
            Self::Preparing(fraction) => fraction,
            Self::Downloading(fraction) => Some(fraction),
            Self::Installing => None,
        }
    }
}

fn act(label: Label, act: fn(&mut AndroidApps)) -> Element {
    button(label).secondary().small().on_press(act).any()
}

fn adding(adding: &Adding) -> Element {
    let bar = match adding.stage.fraction() {
        Some(fraction) => progress(fraction).fill_width(),
        None => progress_indeterminate().fill_width(),
    };
    let label = adding.stage.label();
    column! {
        motion::swap(label, text(Label::translated(label)).caption().muted());
        row! {
            bar.grow(1.0).min_width(0.0);
            act(tr!("settings.android-apps.google.cancel"), AndroidApps::cancel_google);
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center)
        .fill_width();
    }
    .gap(Space::TIGHT)
    .fill_width()
    .any()
}

fn play(app: &App, registration: Option<&Registration>) -> Element {
    column! {
        text(tr!(
            "settings.android-apps.google.play-version",
            version = app.version.as_deref().unwrap_or_default()
        ))
        .label()
        .no_wrap()
        .fill_width();
        text(tr!("settings.android-apps.google.integrity")).caption().muted().fill_width();
        registration.map(|registration| match registration {
            Registration::Copied(device) => notice(
                MaterialSymbol::CONTENT_COPY,
                palette().accent,
                tr!("settings.android-apps.google.registering", device = device.as_str()),
            ),
            Registration::TooEarly => notice(
                MaterialSymbol::INFO,
                palette().warning,
                tr!("settings.android-apps.google.unregistered"),
            ),
        });
        row! {
            spacer().grow(1.0);
            act(tr!("settings.android-apps.google.remove"), AndroidApps::remove_google);
            act(tr!("settings.android-apps.google.register"), AndroidApps::register_device);
            button(tr!("settings.android-apps.google.open-store"))
                .primary()
                .small()
                .on_press(AndroidApps::open_store);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width();
    }
    .gap(Space::NORMAL)
    .fill_width()
    .any()
}

fn microg(app: &App, newest: Option<&GoogleServices>) -> Element {
    let version = app.version.as_deref().unwrap_or_default();
    let is_old = newest.is_some_and(|newest| newest.updates(version));
    row! {
        text(tr!("settings.android-apps.google.version", version = version))
            .label()
            .no_wrap()
            .grow(1.0)
            .min_width(0.0);
        if is_old {
            act(tr!("settings.android-apps.google.update"), AndroidApps::add_microg);
        }
        act(tr!("settings.android-apps.google.open"), AndroidApps::open_services);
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
        button(tr!("settings.android-apps.google.add"))
            .ghost()
            .small()
            .on_press(AndroidApps::add_microg);
        button(labelled(
            MaterialSymbol::ADD,
            tr!("settings.android-apps.google.add-play"),
        ))
        .primary()
        .small()
        .on_press(AndroidApps::add_play);
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .fill_width()
    .any()
}

pub(super) fn google(page: &AndroidApps, reading: &Reading) -> impl View {
    let google = &page.google;
    let standing = match (&google.adding, services(reading)) {
        (Some(going), _) => motion::swap("settings-google-adding", adding(going)),
        (None, Some((app, Edition::Google))) => motion::swap(
            "settings-google-play",
            play(app, google.registration.as_ref()),
        ),
        (None, Some((app, Edition::MicroG))) => motion::swap(
            "settings-google-microg",
            microg(app, google.newest.as_ref()),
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

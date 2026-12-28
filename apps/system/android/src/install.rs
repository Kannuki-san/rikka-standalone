use std::path::PathBuf;

use rikka_android_home::{CancelToken, Error as HomeError, Home, Progress, Release, Stage};
use rikka_android_session::{App as Installed, Candidate};
use rikka_app::prelude::*;
use rikka_app::quit;
use rikka_format::format_bytes;
use rikka_ui::Element;
use rikka_widgets::{column, row};

use crate::page::{action, choices, emblem, page};
use crate::session;

#[derive(Clone, Debug)]
enum Step {
    Reading,
    Offer,
    Downloading(Option<Progress>),
    Asking(Candidate),
    Installing(String),
    Done(Installed),
    Failed(String),
}

/// Makes Android ready if it is not, and installs a package file.
#[derive(State)]
pub(crate) struct Installer {
    #[untracked]
    sender: Sender<Self>,
    #[untracked]
    home: Home,
    #[untracked]
    file: Option<PathBuf>,
    #[untracked]
    cancel: CancelToken,
    step: Step,
}

fn explain(error: &HomeError) -> String {
    let label = match error {
        HomeError::Download(_) => tr!("android.failed.download"),
        HomeError::Space { needed, free } => tr!(
            "android.failed.space",
            needed = &format_bytes(*needed),
            free = &format_bytes(*free)
        ),
        error => tr!("android.failed.other", reason = &error.to_string()),
    };
    label.to_string()
}

impl Installer {
    pub(crate) fn new(sender: Sender<Self>, home: Home, file: Option<PathBuf>) -> Self {
        Self {
            sender,
            home,
            file,
            cancel: CancelToken::new(),
            step: Step::Reading,
        }
    }

    pub(crate) fn start(&mut self) {
        match self.home.system(&Release::pinned()) {
            Some(_) => self.inspect(),
            None => self.step = Step::Offer,
        }
    }

    fn fail(&mut self, error: &dyn std::fmt::Display) {
        let reason = error.to_string();
        self.step = Step::Failed(tr!("android.failed.other", reason = &reason).to_string());
    }

    fn download(&mut self) {
        self.step = Step::Downloading(None);
        self.cancel = CancelToken::new();
        let (home, cancel, sender) = (self.home.clone(), self.cancel.clone(), self.sender.clone());
        spawn_blocking(
            move || {
                home.install(&Release::pinned(), &cancel, move |progress| {
                    let show = move |installer: &mut Self| {
                        installer.step = Step::Downloading(Some(progress));
                    };
                    let _ = sender.send(show);
                })
            },
            |installer: &mut Self, done: rikka_android_home::Result<PathBuf>| match done {
                Ok(_) => installer.inspect(),
                Err(HomeError::Cancelled) => installer.step = Step::Offer,
                Err(error) => installer.step = Step::Failed(explain(&error)),
            },
        );
    }

    fn pause(&mut self) {
        self.cancel.cancel();
    }

    fn inspect(&mut self) {
        let Some(file) = self.file.clone() else {
            return quit();
        };
        self.step = Step::Reading;
        let session = session(&self.home);
        spawn_blocking(
            move || session.inspect(&file),
            |installer: &mut Self, found: rikka_android_session::Result<Candidate>| match found {
                Ok(candidate) => installer.step = Step::Asking(candidate),
                Err(error) => installer.fail(&error),
            },
        );
    }

    fn install(&mut self) {
        let (Some(file), Step::Asking(candidate)) = (self.file.clone(), &self.step) else {
            return;
        };
        self.step = Step::Installing(candidate.label.clone());
        let session = session(&self.home);
        spawn_blocking(
            move || session.install(&file),
            |installer: &mut Self, done: rikka_android_session::Result<Installed>| match done {
                Ok(app) => installer.step = Step::Done(app),
                Err(error) => installer.fail(&error),
            },
        );
    }

    fn open(&mut self) {
        let Step::Done(app) = &self.step else {
            return;
        };
        let (session, package) = (session(&self.home), app.package.clone());
        spawn_blocking(
            move || session.open(&package),
            |installer: &mut Self, done: rikka_android_session::Result<()>| match done {
                Ok(()) => quit(),
                Err(error) => installer.fail(&error),
            },
        );
    }

    fn leave(&mut self) {
        quit();
    }
}

pub(crate) fn view(installer: &Installer) -> impl View {
    let content = match &installer.step {
        Step::Reading => motion::swap("reading", waiting(tr!("android.reading"))),
        Step::Offer => motion::swap("offer", offer()),
        Step::Downloading(progress) => motion::swap("downloading", downloading(*progress)),
        Step::Asking(candidate) => motion::swap("asking", ask(candidate)),
        Step::Installing(name) => motion::swap(
            "installing",
            waiting(tr!("android.installing", name = name.as_str())),
        ),
        Step::Done(app) => motion::swap("done", done(app)),
        Step::Failed(reason) => motion::swap("failed", failed(reason)),
    };
    container(content).padding(Inset::all(Space::WIDE)).fill()
}

fn waiting(message: Label) -> Element {
    container(
        column! {
            spinner().extent(Length::px(32.0));
            text(message).label().muted();
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center),
    )
    .center()
    .fill()
    .any()
}

fn offer() -> Element {
    let release = Release::pinned();
    let sizes = tr!(
        "android.offer.body",
        download = &format_bytes(release.bytes),
        disk = &format_bytes(release.unpacked_bytes)
    );
    page(
        emblem(MaterialSymbol::ANDROID, palette().accent),
        tr!("android.offer.title"),
        text(sizes).label().fill_width(),
        choices(
            tr!("android.action.cancel"),
            Installer::leave,
            action(
                MaterialSymbol::DOWNLOAD,
                tr!("android.offer.accept"),
                Installer::download,
            ),
        ),
    )
}

fn downloading(progress: Option<Progress>) -> Element {
    let is_unpacking = progress.is_some_and(|progress| progress.stage == Stage::Unpacking);
    let heading = match is_unpacking {
        true => tr!("android.download.unpacking"),
        false => tr!("android.download.running"),
    };
    let bar = match progress {
        Some(progress) => rikka_widgets::progress(progress.fraction())
            .fill_width()
            .any(),
        None => progress_indeterminate().fill_width().any(),
    };
    let numbers = progress.map(|progress| {
        let (done, total) = (format_bytes(progress.done), format_bytes(progress.total));
        row! {
            text(format!("{:.0}%", progress.fraction() * 100.0)).caption().muted().tabular();
            spacer().grow(1.0);
            text(format!("{done} / {total}")).caption().muted().tabular();
        }
        .fill_width()
    });
    let body = column! {
        bar;
        numbers;
    }
    .gap(Space::SNUG)
    .fill_width();
    page(
        emblem(MaterialSymbol::DOWNLOADING, palette().accent),
        heading,
        body,
        choices(tr!("android.action.stop"), Installer::pause, None),
    )
}

fn ask(candidate: &Candidate) -> Element {
    let name = candidate.label.as_str();
    let version = candidate.version.as_deref().unwrap_or_default();
    let (heading, version, accept) = match &candidate.installed {
        Some(before) => (
            tr!("android.app.update", name = name),
            tr!(
                "android.app.versions",
                before = before.as_str(),
                version = version
            ),
            tr!("android.action.update"),
        ),
        None => (
            tr!("android.app.install", name = name),
            tr!("android.app.version", version = version),
            tr!("android.action.install"),
        ),
    };
    let body = column! {
        text(version).label().fill_width();
        text(candidate.package.clone()).caption().muted().fill_width();
        if !candidate.permissions.is_empty() {
            text(tr!("android.app.asks")).label().fill_width();
            text(candidate.permissions.join("\n")).caption().muted().fill_width();
        }
    }
    .gap(Space::SNUG)
    .fill_width();
    page(
        emblem(MaterialSymbol::ANDROID, palette().accent),
        heading,
        scrollable(body).fill(),
        choices(
            tr!("android.action.cancel"),
            Installer::leave,
            action(MaterialSymbol::INSTALL_DESKTOP, accept, Installer::install),
        ),
    )
}

fn done(app: &Installed) -> Element {
    page(
        emblem(MaterialSymbol::CHECK_CIRCLE, palette().success),
        tr!("android.done.title", name = app.label.as_str()),
        text(tr!("android.done.body")).label().fill_width(),
        choices(
            tr!("android.action.close"),
            Installer::leave,
            action(
                MaterialSymbol::OPEN_IN_NEW,
                tr!("android.action.open"),
                Installer::open,
            ),
        ),
    )
}

fn failed(reason: &str) -> Element {
    page(
        emblem(MaterialSymbol::ERROR, palette().danger),
        tr!("android.failed.title"),
        text(reason.to_owned()).label().fill_width(),
        choices(
            tr!("android.action.close"),
            Installer::leave,
            action(
                MaterialSymbol::REFRESH,
                tr!("android.action.again"),
                Installer::start,
            ),
        ),
    )
}

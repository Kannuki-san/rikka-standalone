use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;

use rikka_app::Sender;
use rikka_app::prelude::*;
use rikka_dialog::{Chooser, ChooserResponse};
use rikka_file_kind::{Kind, Media, Neighbours, Step};
use rikka_file_view::{FileView, linked_file};
use rikka_ui::search::Action;
use rikka_widgets::column;

use crate::bar;
use crate::open_file::OpenFile;
use crate::screen::{Screen, Written};
use crate::watching::Watching;

const LISTING: &str = "viewer.listing";
const REREADING: &str = "viewer.rereading";
const STAGE: &str = "viewer.stage";
const LEAVING: &str = "viewer.leaving";

#[derive(Debug, State)]
pub(crate) struct Viewer {
    file: OpenFile,
    #[state]
    screen: Screen,
    shown: ShownFile,
    neighbours: Option<Arc<Neighbours>>,
    navigations: u64,
    choosing: bool,
    notice: Option<Label>,
    leaving: Option<Leaving>,
    #[untracked]
    watching: Option<Watching>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaving {
    Asking,
    Saving,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct ShownFile(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Navigation {
    Chosen,
    Link,
    Neighbour,
}

impl Viewer {
    pub(crate) fn open(mut file: OpenFile) -> Self {
        Self::showing(Screen::open(&mut file), file)
    }

    pub(crate) fn empty() -> Self {
        Self::showing(Screen::empty(), OpenFile::empty())
    }

    fn showing(screen: Screen, file: OpenFile) -> Self {
        Self {
            file,
            screen,
            shown: ShownFile::default(),
            neighbours: None,
            navigations: 0,
            choosing: false,
            notice: None,
            leaving: None,
            watching: None,
        }
    }

    pub(crate) fn watched_by(mut self, sender: Sender<Viewer>) -> Self {
        self.watching = Some(Watching::new(sender));
        self
    }

    pub(crate) fn title(&self) -> Label {
        match self.file.name() {
            "" => tr!("viewer.title"),
            name => Label::from(name),
        }
    }

    pub(crate) fn start(&mut self) {
        self.list();
        self.start_screen();
    }

    fn start_screen(&mut self) {
        if let Some(watching) = &self.watching {
            watching.turn_to(self.file.path());
        }
        match &mut self.screen {
            Screen::File(_) => act_keyed(self.shown, Viewer::file_view, FileView::start),
            Screen::Page(page) => page.start(),
            Screen::Status(_) => {}
        }
    }

    pub(crate) fn rewritten(&mut self) {
        skip_view();
        if !matches!(self.screen, Screen::File(_)) {
            return;
        }
        let (path, shown) = (self.file.path().to_path_buf(), self.shown);
        spawn_blocking_keyed(
            REREADING,
            move || rikka_file_kind::probe(&path).ok().flatten(),
            move |viewer: &mut Viewer, media: Option<Media>| viewer.reread(shown, media),
        );
    }

    fn reread(&mut self, shown: ShownFile, media: Option<Media>) {
        let before = self.file.media();
        let Some(media) = media.filter(|media| {
            self.shown == shown
                && media.bytes > 0
                && media.kind() != Kind::Text
                && before.is_none_or(|before| before.stamp != media.stamp)
        }) else {
            return skip_view();
        };
        self.file.set_media(media);
        let path = self.file.path().to_path_buf();
        act_keyed(shown, Viewer::file_view, move |view: &mut FileView| {
            view.reload(&path, media);
        });
    }

    fn file_view(&mut self, shown: ShownFile) -> Option<&mut FileView> {
        match &mut self.screen {
            Screen::File(view) if self.shown == shown => Some(view),
            _ => None,
        }
    }

    fn within_file(&self, content: Element) -> Element {
        match &self.screen {
            Screen::File(_) => scope_keyed(self.shown, Viewer::file_view, content),
            Screen::Page(_) | Screen::Status(_) => content,
        }
    }

    fn list(&self) {
        cancel(LISTING);
        let Some(kind) = self.file.kind() else {
            return;
        };
        let path = self.file.path().to_path_buf();
        spawn_blocking_keyed(
            LISTING,
            move || Neighbours::scan(&path, kind),
            |viewer: &mut Viewer, neighbours| viewer.neighbours = Some(Arc::new(neighbours)),
        );
    }

    pub(crate) fn choose(&mut self) {
        if self.choosing || self.screen.unsaved() {
            return skip_view();
        }
        self.choosing = true;
        let chooser = Chooser::open(tr!("viewer.open.title").to_string())
            .accept_label(tr!("viewer.open.accept").to_string())
            .parent(window_identifier());
        let chooser = match self.file.path().parent() {
            Some(folder) => chooser.current_folder(folder),
            None => chooser,
        };
        spawn_blocking(move || chooser.run(), Viewer::chosen);
        skip_view();
    }

    fn chosen(&mut self, response: rikka_dialog::Result<ChooserResponse>) {
        self.choosing = false;
        match response {
            Ok(ChooserResponse::Files(paths)) => {
                self.notice = None;
                if let Some(path) = paths.into_iter().next() {
                    self.visit(path, Navigation::Chosen);
                }
            }
            Ok(ChooserResponse::Cancelled) => skip_view(),
            Err(error) => {
                self.notice = Some(tr!("viewer.open.unasked", reason = &error.to_string()));
            }
        }
    }

    fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    pub(crate) fn ask_to_close(&mut self) {
        match self.screen.unsaved() {
            true => {
                self.leaving.get_or_insert(Leaving::Asking);
            }
            false => request_window(WindowRequest::Close),
        }
    }

    fn answer_leaving(&mut self, answer: Unsaved) {
        match answer {
            Unsaved::Cancel => self.leaving = None,
            Unsaved::Discard => request_window(WindowRequest::Close),
            Unsaved::Save => {
                self.leaving = Some(Leaving::Saving);
                self.screen.save();
            }
        }
    }

    pub(crate) fn written(&mut self, written: Written) {
        let Some(page) = self.screen.page_of(&written.path) else {
            return skip_view();
        };
        page.saved(written);
        if self
            .leaving
            .take_if(|leaving| *leaving == Leaving::Saving)
            .is_some()
            && !self.screen.unsaved()
        {
            request_window(WindowRequest::Close);
        }
    }

    pub(crate) fn follow(&mut self, target: &str) {
        if self.screen.unsaved() {
            return;
        }
        if let Some(path) = linked_file(self.file.path(), target) {
            self.visit(path, Navigation::Link);
        }
    }

    pub(crate) fn step(&mut self, step: Step) {
        if self.screen.unsaved() {
            return;
        }
        let Some(neighbours) = &mut self.neighbours else {
            return;
        };
        let Some(path) = neighbours.step(step) else {
            return;
        };
        Arc::make_mut(neighbours).move_to(&path);
        self.visit(path, Navigation::Neighbour);
    }

    fn visit(&mut self, path: PathBuf, visit: Navigation) {
        self.navigations += 1;
        let number = self.navigations;
        spawn_blocking(
            move || OpenFile::open(path),
            move |viewer: &mut Viewer, file: OpenFile| viewer.opened(number, file, visit),
        );
    }

    fn opened(&mut self, number: u64, file: OpenFile, visit: Navigation) {
        if number != self.navigations || self.screen.unsaved() {
            return;
        }
        let missing = file.error().is_some_and(|error| {
            matches!(error.kind(), ErrorKind::NotFound | ErrorKind::IsADirectory)
        });
        if visit == Navigation::Link && missing {
            return;
        }
        self.show(file);
        match visit {
            Navigation::Chosen | Navigation::Link => {
                self.neighbours = None;
                self.list();
            }
            Navigation::Neighbour => {}
        }
    }

    fn show(&mut self, file: OpenFile) {
        motion::reshape();
        self.file = file;
        self.screen = Screen::open(&mut self.file);
        self.shown = ShownFile(self.shown.0 + 1);
        self.start_screen();
    }

    pub(crate) fn open_as_admin(&mut self) {
        self.navigations += 1;
        let number = self.navigations;
        let path = self.file.path().to_path_buf();
        spawn_blocking(
            move || OpenFile::open_as_admin(path),
            move |viewer: &mut Viewer, file: OpenFile| viewer.elevated(number, file),
        );
    }

    fn elevated(&mut self, number: u64, file: OpenFile) {
        let dismissed = file
            .error()
            .is_some_and(|error| error.kind() == ErrorKind::PermissionDenied);
        if number != self.navigations || dismissed {
            skip_view();
            return;
        }
        self.show(file);
    }
}

pub(crate) fn view(viewer: &Viewer) -> impl View {
    let path = viewer.file.path();
    let notice = viewer.notice.as_ref().map(|notice| {
        container(motion::swap(
            notice.to_string(),
            banner(notice.clone()).on_dismiss(tr!("viewer.open.dismiss"), Viewer::dismiss_notice),
        ))
        .fill_width()
    });
    let mut stage = container(
        column! {
            collapsible(notice).fill_width();
            page_stack(
                viewer.neighbours.as_deref().map_or(0, Neighbours::index),
                column! {
                    viewer.within_file(viewer.screen.stage());
                }
                .grow(1.0)
                .fill_width(),
            )
            .named(path)
            .grow(1.0)
            .fill_width();
            column! {
                viewer.screen.controls().map(|controls| {
                    viewer
                        .within_file(controls)
                        .keyed("controls")
                        .transition(motion::drift(Edge::Bottom))
                });
                bar::status(
                    &viewer.file,
                    viewer.neighbours.as_deref(),
                    viewer.screen.unsaved(),
                    viewer
                        .screen
                        .detail()
                        .map(|detail| motion::swap(path, viewer.within_file(detail))),
                );
            }
            .gap(Space::SNUG)
            .padding(Inset::xy(12.0, 10.0));
        }
        .fill(),
    )
    .on_command(Command::Open, Viewer::choose)
    .on_command(Command::Save, |screen: &mut Screen| screen.save())
    .on_command(Command::Find, |screen: &mut Screen| screen.open_find(false))
    .on_chord(Key::Char('h'), Modifiers::CONTROL, |screen: &mut Screen| {
        screen.open_find(true)
    })
    .on_command(Command::FindNext, |screen: &mut Screen| {
        screen.find(Action::Step(rikka_ui::search::Step::Next))
    })
    .on_command(Command::FindPrevious, |screen: &mut Screen| {
        screen.find(Action::Step(rikka_ui::search::Step::Previous))
    })
    .on_command(Command::Back, |viewer: &mut Viewer| {
        viewer.step(Step::Previous)
    })
    .on_command(Command::Forward, |viewer: &mut Viewer| {
        viewer.step(Step::Next)
    });
    if matches!(viewer.screen, Screen::File(_)) {
        for (key, step) in [
            (Key::PageUp, Step::Previous),
            (Key::ArrowLeft, Step::Previous),
            (Key::PageDown, Step::Next),
            (Key::ArrowRight, Step::Next),
        ] {
            stage = stage.on_chord(key, Modifiers::NONE, move |viewer: &mut Viewer| {
                viewer.step(step);
            });
        }
    }
    if viewer.screen.is_finding() {
        stage = stage.on_chord(Key::Escape, Modifiers::NONE, |screen: &mut Screen| {
            screen.find(Action::Close)
        });
    }
    let prompt = viewer.leaving.map(|leaving| {
        unsaved_prompt(
            viewer.file.name(),
            leaving == Leaving::Saving,
            Viewer::answer_leaving,
        )
        .keyed(LEAVING)
        .centered_on(STAGE)
        .with_scrim()
    });
    column_of(
        std::iter::once(stage.fill().build().keyed(STAGE)).chain(prompt.into_iter().flatten()),
    )
    .fill()
}

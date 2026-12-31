mod leaving;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use ade_config::Pin;
use ade_search::Index;
use ade_shelf::Extent;
use ade_thread::Summary;
use rikka_app::prelude::*;
use rikka_llm_accounts::AccountsChanged;
use rikka_sync::Mutex;

use crate::frame::Doors;
use crate::occupancy::Edits;
use crate::project::{self, Library, Project, ProjectHandle, Realm, Renaming, Scope};
use crate::roster::Roster;
use crate::screen::Screen;
use crate::settings::{Section, Settings};
use crate::setup::Setup;

pub(crate) use leaving::Leaving;

const RETIRE_AFTER: Duration = Duration::from_secs(10 * 60);
const RETIRING: &str = "ade-retire";
const FORGETTING: &str = "ade-forget-index";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ProjectId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct FrameId(u64);

impl FrameId {
    pub(crate) const FIRST: FrameId = FrameId(0);
}

#[derive(Default, State)]
pub(crate) struct Projects {
    #[untracked]
    live: HashMap<ProjectId, Project>,
    #[untracked]
    ids: BTreeMap<PathBuf, ProjectId>,
    #[untracked]
    next: u64,
    roster: Revision,
}

impl Projects {
    pub(crate) fn project_of(projects: &mut Projects, id: ProjectId) -> Option<&mut Project> {
        projects.live.get_mut(&id)
    }

    fn id_of(&mut self, root: &Path) -> ProjectId {
        if let Some(id) = self.ids.get(root) {
            return *id;
        }
        let id = ProjectId(self.next);
        self.next += 1;
        self.ids.insert(root.to_owned(), id);
        id
    }

    pub(crate) fn get(&self, id: ProjectId) -> Option<&Project> {
        self.roster.read();
        self.live.get(&id)
    }

    pub(crate) fn find(&self, root: &Path) -> Option<ProjectId> {
        self.roster.read();
        self.ids
            .get(root)
            .copied()
            .filter(|id| self.live.contains_key(id))
    }

    fn insert(&mut self, id: ProjectId, project: Project) {
        self.roster.changed();
        self.live.insert(id, project);
    }

    fn remove(&mut self, id: ProjectId) -> Option<Project> {
        let removed = self.live.remove(&id);
        if removed.is_some() {
            self.roster.changed();
        }
        removed
    }

    fn ids(&self) -> Vec<ProjectId> {
        self.live.keys().copied().collect()
    }
}

impl std::fmt::Debug for Projects {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Projects")
            .field("live", &self.live.len())
            .finish_non_exhaustive()
    }
}

#[derive(State)]
pub(crate) struct Core {
    setup: Tracked<Setup>,
    #[state]
    projects: Projects,
}

impl Core {
    pub(crate) fn work<R>(
        &mut self,
        id: ProjectId,
        act: impl FnOnce(&mut Project, &mut Setup) -> R,
    ) -> Option<R> {
        let Core { projects, setup } = self;
        let project = projects.live.get_mut(&id)?;
        let done = act(project, setup);
        project.settle();
        Some(done)
    }

    pub(crate) fn work_here<R>(
        &mut self,
        act: impl FnOnce(&mut Project, &mut Setup) -> R,
    ) -> Option<R> {
        match scope_key::<ProjectId>() {
            Some(id) => self.work(id, act),
            None => {
                tracing::error!("a project action ran outside any project");
                None
            }
        }
    }
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("projects", &self.projects)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entrance {
    Resumed,
    Fresh,
    Thread(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Untrusted {
    root: PathBuf,
    entrance: Entrance,
}

#[derive(State)]
pub(crate) struct Workbench {
    #[state]
    core: Core,
    #[state]
    roster: Roster,
    #[state]
    settings: Settings,
    glances: Tracked<BTreeMap<PathBuf, Rc<[Summary]>>>,
    extents: Tracked<BTreeMap<PathBuf, Extent>>,
    libraries: Tracked<BTreeMap<FrameId, Library>>,
    #[untracked]
    index: Arc<Mutex<Index>>,
    renamings: Tracked<BTreeMap<FrameId, Renaming>>,
    untrusted: Tracked<BTreeMap<FrameId, Untrusted>>,
    leaving: Tracked<BTreeMap<FrameId, Leaving>>,
    #[untracked]
    doors: Doors,
    #[untracked]
    next_frame: u64,
}

impl Workbench {
    pub(crate) fn load(doors: Doors) -> Workbench {
        Workbench {
            core: Core {
                setup: Tracked::new(Setup::load()),
                projects: Projects::default(),
            },
            roster: Roster::default(),
            settings: Settings::default(),
            glances: Tracked::default(),
            extents: Tracked::default(),
            libraries: Tracked::default(),
            index: Arc::default(),
            renamings: Tracked::default(),
            untrusted: Tracked::default(),
            leaving: Tracked::default(),
            doors,
            next_frame: FrameId::FIRST.0 + 1,
        }
    }

    pub(crate) fn doors(&self) -> &Doors {
        &self.doors
    }

    pub(crate) fn setup(&self) -> &Setup {
        &self.core.setup
    }

    fn setup_mut(&mut self) -> &mut Setup {
        &mut self.core.setup
    }

    pub(crate) fn roster(&self) -> &Roster {
        &self.roster
    }

    pub(crate) fn roster_mut(&mut self) -> &mut Roster {
        &mut self.roster
    }

    pub(crate) fn settings(&self) -> &Settings {
        &self.settings
    }

    pub(crate) fn project(&self, id: ProjectId) -> Option<&Project> {
        self.core.projects.get(id)
    }

    pub(crate) fn here(&self) -> Option<&Project> {
        self.project(scope_key::<ProjectId>()?)
    }

    pub(crate) fn live(&self, root: &Path) -> Option<ProjectId> {
        self.core.projects.find(root)
    }

    pub(crate) fn shows_sidebar(&self) -> bool {
        !self.setup().config.hides_sidebar()
    }

    pub(crate) fn toggle_sidebar(&mut self) {
        motion::reshape();
        let config = &mut self.setup_mut().config;
        config.set_hides_sidebar(!config.hides_sidebar());
    }

    pub(crate) fn keep_work_share(&mut self) {
        let setup = self.core.setup.nested_mut();
        setup.config.set_work_share(setup.work_share.get());
        skip_view();
    }

    pub(crate) fn shows_tool_details(&self) -> bool {
        self.setup().config.shows_tool_details()
    }

    pub(crate) fn toggle_tool_details(&mut self) {
        let config = &mut self.setup_mut().config;
        let shown = !config.shows_tool_details();
        config.set_shows_tool_details(shown);
        for id in self.core.projects.ids() {
            within(id, move |project, _| project.show_tool_details(shown));
        }
    }

    pub(crate) fn shelf(&self) -> &[PathBuf] {
        self.setup().config.projects()
    }

    pub(crate) fn is_folded(&self, root: &Path) -> bool {
        self.setup().config.is_folded(root)
    }

    pub(crate) fn sections(&self) -> [Realm; 2] {
        match self.setup().config.lists_projects_first() {
            true => [Realm::Project, Realm::Chat],
            false => [Realm::Chat, Realm::Project],
        }
    }

    pub(crate) fn swap_sections(&mut self) {
        let config = &mut self.setup_mut().config;
        let first = config.lists_projects_first();
        config.set_lists_projects_first(!first);
    }

    pub(crate) fn pinned(&self) -> &[Pin] {
        self.setup().config.pinned()
    }

    pub(crate) fn is_pinned(&self, root: &Path, thread: &str) -> bool {
        self.setup().config.is_pinned(root, thread)
    }

    pub(crate) fn pin(&mut self, pin: Pin) {
        self.setup_mut().config.pin(pin);
    }

    pub(crate) fn unpin(&mut self, pin: &Pin) {
        self.setup_mut().config.unpin(&pin.project, &pin.thread);
    }

    pub(crate) fn move_pin(&mut self, pin: &Pin, before: Option<&Pin>) {
        self.setup_mut().config.move_pin(pin, before);
    }

    pub(crate) fn move_project(&mut self, root: &Path, before: Option<&Path>) {
        self.setup_mut().config.move_project(root, before);
    }

    pub(crate) fn glance(&self, root: &Path) -> Option<&[Summary]> {
        self.glances.get(root).map(|listed| &listed[..])
    }

    pub(crate) fn next_frame(&mut self) -> FrameId {
        let id = FrameId(self.next_frame);
        self.next_frame += 1;
        id
    }

    pub(crate) fn work_here<R>(
        &mut self,
        act: impl FnOnce(&mut Project, &mut Setup) -> R,
    ) -> Option<R> {
        self.core.work_here(act)
    }

    pub(crate) fn glance_shelf(&self) {
        let shelf = self.shelf().iter().map(PathBuf::as_path);
        for root in shelf.chain(project::chat_root()) {
            if self.live(root).is_none() {
                glance(root.to_owned());
            }
        }
    }

    fn glanced(&mut self, root: PathBuf, listed: Vec<Summary>) {
        if self.live(&root).is_some() {
            skip_view();
            return;
        }
        let arrived = self.glances.insert(root, listed.into()).is_none();
        if arrived {
            self.threads_arrived();
        }
    }

    pub(crate) fn threads_arrived(&mut self) {
        if self.libraries.is_empty() {
            return;
        }
        for library in self.libraries.values_mut() {
            library.read_more();
        }
        self.search_again();
    }

    fn search_again(&self) {
        for frame in self.libraries.keys() {
            project::search_threads(self, *frame);
        }
    }

    pub(crate) fn show(&mut self, frame: FrameId, root: PathBuf) {
        self.open(frame, root, Entrance::Resumed);
    }

    pub(crate) fn begin_in(&mut self, frame: FrameId, root: PathBuf) {
        self.open(frame, root, Entrance::Fresh);
    }

    pub(crate) fn begin_here(&mut self, frame: FrameId) {
        self.close_library(frame);
        self.work_here(|project, setup| project.begin(setup));
    }

    pub(crate) fn begin_chat(&mut self, frame: FrameId) {
        match project::chat_root() {
            Some(root) => self.begin_in(frame, root.to_owned()),
            None => tracing::error!("there is no home folder to keep chats in"),
        }
    }

    pub(crate) fn shows_chats(&self) -> bool {
        project::chat_root()
            .and_then(|root| self.live(root))
            .is_some_and(|id| self.roster.shown_in(id).is_some())
    }

    pub(crate) fn choose_in(&mut self, frame: FrameId, root: PathBuf, thread: String) {
        self.open(frame, root, Entrance::Thread(thread));
    }

    pub(crate) fn untrusted(&self, frame: FrameId) -> Option<&Path> {
        self.untrusted
            .get(&frame)
            .map(|untrusted| untrusted.root.as_path())
    }

    pub(crate) fn trust(&mut self, frame: FrameId) {
        let Some(Untrusted { root, entrance }) = self.untrusted.remove(&frame) else {
            return;
        };
        self.setup_mut().config.trust(&root);
        self.open(frame, root, entrance);
    }

    pub(crate) fn decline(&mut self, frame: FrameId) {
        self.untrusted.remove(&frame);
    }

    fn open(&mut self, frame: FrameId, root: PathBuf, entrance: Entrance) {
        self.untrusted.remove(&frame);
        self.close_library(frame);
        let realm = Realm::of(&root);
        if realm == Realm::Chat
            && let Err(error) = std::fs::create_dir_all(&root)
        {
            tracing::error!(%error, "failed to prepare the chats’ folder");
        }
        if !root.is_dir() {
            self.forget(&root);
            return;
        }
        if realm == Realm::Project && !self.setup().config.is_trusted(&root) {
            self.roster.set_screen(frame, Screen::Work);
            self.untrusted.insert(frame, Untrusted { root, entrance });
            return;
        }
        let Some(id) = self.enter(frame, root) else {
            return;
        };
        match entrance {
            Entrance::Resumed => {}
            Entrance::Fresh => within(id, |project, setup| project.begin(setup)),
            Entrance::Thread(thread) => within(id, move |project, setup| {
                project.choose(thread.clone(), setup);
            }),
        }
    }

    fn enter(&mut self, frame: FrameId, root: PathBuf) -> Option<ProjectId> {
        if Realm::of(&root) == Realm::Project {
            self.setup_mut().config.add_project(&root);
        }
        let id = match self.live(&root) {
            Some(id) => id,
            None => self.revive(frame, root)?,
        };
        if let Some(other) = self.roster.shown_in(id).filter(|other| *other != frame) {
            self.close_library(other);
            self.roster.raise(other);
            return Some(id);
        }
        if let Some(previous) = self
            .roster
            .show(frame, Some(id))
            .filter(|previous| *previous != id)
        {
            self.retire_later(previous);
        }
        Some(id)
    }

    pub(crate) fn take_over(&mut self, frame: FrameId, root: PathBuf) {
        if let Some(id) = self.live(&root)
            && let Some(other) = self.roster.shown_in(id).filter(|other| *other != frame)
        {
            self.roster.show(other, None);
        }
        self.show(frame, root);
    }

    fn revive(&mut self, frame: FrameId, root: PathBuf) -> Option<ProjectId> {
        let sender = self.roster.sender(frame)?.clone();
        let id = self.core.projects.id_of(&root);
        let handle = ProjectHandle::new(sender, id);
        let project = Project::new(id, root.clone(), self.setup(), &handle);
        self.core.projects.insert(id, project);
        self.glances.remove(&root);
        within(id, |project, setup| project.start(setup));
        Some(id)
    }

    pub(crate) fn forget(&mut self, root: &Path) {
        self.setup_mut().config.remove_project(root);
        self.glances.remove(root);
        self.extents.remove(root);
        for library in self.libraries.values_mut() {
            library.leave(root);
        }
        self.renamings
            .retain(|_, renaming| renaming.pin().project != root);
        let Some(id) = self.live(root) else {
            return;
        };
        if let Some(frame) = self.roster.shown_in(id) {
            self.roster.show(frame, None);
        }
        if self.roster.edits_of(id) != Edits::Saved {
            within(id, |project, _| project.discard_edits());
        }
        self.retire(id);
    }

    pub(crate) fn fold(&mut self, root: &Path, folded: bool) {
        self.setup_mut().config.set_folded(root, folded);
        self.extents.remove(root);
    }

    pub(crate) fn extent(&self, root: &Path) -> Extent {
        self.extents.get(root).copied().unwrap_or_default()
    }

    pub(crate) fn extend(&mut self, root: PathBuf, extent: Extent) {
        self.extents.insert(root, extent);
    }

    pub(crate) fn library(&self, frame: FrameId) -> Option<&Library> {
        self.libraries.get(&frame)
    }

    pub(crate) fn library_mut(&mut self, frame: FrameId) -> Option<&mut Library> {
        self.libraries.get_mut(&frame)
    }

    pub(crate) fn open_library(&mut self, frame: FrameId, root: PathBuf) {
        let scope = Scope::Within(root);
        if let Some(library) = self.library_mut(frame) {
            library.turn_to(scope);
            return;
        }
        self.libraries.insert(frame, Library::new(scope));
        project::search_threads(self, frame);
    }

    pub(crate) fn index(&self) -> Arc<Mutex<Index>> {
        Arc::clone(&self.index)
    }

    fn forget_index(&mut self) {
        if self.libraries.is_empty() {
            project::dispose(std::mem::take(&mut self.index));
        }
        skip_view();
    }

    pub(crate) fn delete(&mut self, doomed: impl IntoIterator<Item = Pin>) {
        let mut threads: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for pin in doomed {
            if self.is_pinned(&pin.project, &pin.thread) {
                self.unpin(&pin);
            }
            threads.entry(pin.project).or_default().push(pin.thread);
        }
        for (root, threads) in threads {
            match self.live(&root) {
                Some(id) => within(id, move |project, _| project.delete_all(&threads)),
                None => self.discard(root, threads),
            }
        }
        act_unscoped(|workbench: &mut Workbench| {
            workbench.search_again();
            workbench.forget_index();
        });
    }

    fn discard(&mut self, root: PathBuf, threads: Vec<String>) {
        let kept: Rc<[Summary]> = self
            .glance(&root)
            .unwrap_or_default()
            .iter()
            .filter(|summary| !threads.iter().any(|thread| thread == summary.id()))
            .cloned()
            .collect();
        self.glances.insert(root.clone(), kept);
        let threads: Arc<[String]> = threads.into();
        let discarding = (root.clone(), Arc::clone(&threads));
        unscoped(|| {
            spawn_blocking(
                move || project::discard(&discarding.0, &discarding.1),
                move |workbench: &mut Workbench, discarded: Result<(), String>| {
                    if let Err(reason) = discarded {
                        workbench.report_undeleted(&reason);
                    }
                    workbench.discarded(&root, &threads);
                },
            );
        });
    }

    fn report_undeleted(&mut self, reason: &str) {
        tracing::warn!(%reason, "failed to delete threads");
        for library in self.libraries.values_mut() {
            library.report(tr!("ade.library.undeleted", reason = reason).into());
        }
    }

    fn discarded(&mut self, root: &Path, threads: &Arc<[String]>) {
        match self.live(root) {
            Some(id) => {
                let threads = Arc::clone(threads);
                within(id, move |project, _| project.delete_all(&threads));
            }
            None => glance(root.to_owned()),
        }
    }

    pub(crate) fn renaming(&self, frame: FrameId) -> Option<&Renaming> {
        self.renamings.get(&frame)
    }

    pub(crate) fn open_renaming(&mut self, frame: FrameId, pin: Pin, title: &str) {
        self.renamings.insert(frame, Renaming::new(pin, title));
    }

    pub(crate) fn take_renaming(&mut self, frame: FrameId) -> Option<Renaming> {
        self.renamings.remove(&frame)
    }

    pub(crate) fn close_renaming(&mut self, frame: FrameId) {
        self.renamings.remove(&frame);
    }

    pub(crate) fn close_library(&mut self, frame: FrameId) {
        if !self.libraries.contains_key(&frame) {
            return;
        }
        self.libraries.remove(&frame);
        unscoped(|| {
            after_keyed(FORGETTING, RETIRE_AFTER, |workbench: &mut Workbench| {
                workbench.forget_index();
            });
        });
    }

    pub(crate) fn retire_later(&self, id: ProjectId) {
        unscoped(|| {
            after_keyed(
                (RETIRING, id),
                RETIRE_AFTER,
                move |workbench: &mut Workbench| workbench.retire(id),
            );
        });
    }

    fn retire(&mut self, id: ProjectId) {
        if self.roster.shown_in(id).is_some() || self.roster.is_occupied(id) {
            skip_view();
            return;
        }
        let Some(project) = self.core.projects.remove(id) else {
            skip_view();
            return;
        };
        self.roster.forget_occupancy(id);
        let listed: Rc<[Summary]> = project.listed().into();
        let root = project.root().to_owned();
        let realm = project.realm();
        drop(project);
        if realm == Realm::Chat {
            spawn_blocking(project::clear_temporary, |(): ()| skip_view());
        }
        if realm == Realm::Chat || self.shelf().contains(&root) {
            self.glances.insert(root, listed);
        }
        self.roster.settle_residency();
    }

    fn hide(&mut self, frame: FrameId) {
        self.untrusted.remove(&frame);
        self.close_library(frame);
        self.renamings.remove(&frame);
        if self.roster.frame(frame).map(|shown| shown.screen()) == Some(Screen::Settings) {
            self.settings.leave();
        }
        if let Some(previous) = self.roster.hide(frame) {
            self.retire_later(previous);
        }
        self.roster.settle_residency();
    }

    pub(crate) fn open_settings(&mut self, frame: FrameId, section: Section) {
        self.settings.select(section);
        if self.roster.settings_frame() == Some(frame) {
            return;
        }
        self.roster.set_screen(frame, Screen::Settings);
        let shown = self
            .roster
            .frame(frame)
            .and_then(|shown| shown.shown())
            .and_then(|id| self.core.projects.get(id));
        let (root, hub) = match shown {
            Some(project) => (
                (project.realm() == Realm::Project).then(|| project.root().to_owned()),
                project.hub().clone(),
            ),
            None => (None, project::hub(None)),
        };
        let web = self.core.setup.web.clone();
        self.settings.reread(root, hub, web);
    }

    pub(crate) fn leave_settings(&mut self, frame: FrameId) {
        self.roster.set_screen(frame, Screen::Work);
        self.settings.leave();
    }

    pub(crate) fn sleeping(&mut self) {
        for id in self.core.projects.ids() {
            within(id, |project, _| project.sleeping());
        }
    }

    pub(crate) fn waking(&mut self) {
        for id in self.core.projects.ids() {
            within(id, |project, setup| project.waking(setup));
        }
    }

    pub(crate) fn accounts_changed(&mut self, announced: AccountsChanged) {
        self.setup_mut().llm.apply_change(announced);
        for id in self.core.projects.ids() {
            within(id, |project, setup| project.reconsider(setup));
        }
    }
}

pub(crate) fn within(id: ProjectId, act: impl Fn(&mut Project, &mut Setup) + 'static) {
    act_keyed(id, Projects::project_of, move |core: &mut Core| {
        core.work_here(&act);
    });
}

fn glance(root: PathBuf) {
    let reading = root.clone();
    spawn_blocking(
        move || project::glance(&reading),
        move |workbench: &mut Workbench, listed: Vec<Summary>| {
            workbench.glanced(root.clone(), listed);
        },
    );
}

impl std::fmt::Debug for Workbench {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Workbench")
            .field("projects", &self.core.projects)
            .field("roster", &self.roster)
            .finish_non_exhaustive()
    }
}

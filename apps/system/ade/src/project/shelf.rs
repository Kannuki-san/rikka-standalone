use std::path::{Path, PathBuf};
use std::rc::Rc;

use ade_config::Pin;
use ade_shelf::{Excerpt, Extent};
use ade_thread::Summary;
use rikka_app::prelude::*;
use rikka_ui::{
    DragAction, DragEnd, DragOffer, Event, EventCtx, Handler, clear_drag_payload, has_drag_payload,
    take_drag_payload,
};
use rikka_widgets::{Lift, Reordered, Transfer, drop_zone};

use crate::frame;
use crate::labels;
use crate::project::library;
use crate::project::realm::{Realm, chat_root, name_of};
use crate::project::sidebar::{Line, Standing};
use crate::project::state::Project;
use crate::workbench::{FrameId, ProjectId, Workbench};

const TREE: &str = "ade-shelf";
const GROUP: &str = "ade-project";

#[derive(Clone)]
struct ProjectDrag(PathBuf);

#[derive(Clone, Debug)]
enum Target {
    Section,
    Project(PathBuf),
    Thread(Pin),
    Pinned(Pin),
    Extent(PathBuf, Extent),
    Library(PathBuf),
    Nothing,
}

impl Target {
    fn is_section(&self) -> bool {
        matches!(self, Target::Section)
    }

    fn is_project(&self) -> bool {
        matches!(self, Target::Project(_))
    }

    fn is_pinned(&self) -> bool {
        matches!(self, Target::Pinned(_))
    }
}

#[derive(Clone, Copy)]
enum Shift {
    Up,
    Down,
}

#[derive(Default)]
struct Tree {
    items: Vec<ListItem>,
    targets: Vec<Target>,
    selected: Option<usize>,
}

impl Tree {
    fn push(&mut self, item: ListItem, target: Target) {
        self.items.push(item);
        self.targets.push(target);
    }
}

pub(super) fn view(workbench: &Workbench, here: &Project, frame: FrameId) -> Element {
    let mut tree = Tree::default();
    pinned(&mut tree, workbench, here, frame);
    for realm in workbench.sections() {
        match realm {
            Realm::Chat => chats(&mut tree, workbench, here, frame),
            Realm::Project => projects(&mut tree, workbench, here, frame),
        }
    }
    let Tree {
        items,
        targets,
        selected,
    } = tree;
    let selected = selected.filter(|_| !library::is_shown(workbench, frame));
    let targets: Rc<[Target]> = targets.into();
    let lifting = Rc::clone(&targets);
    let reordering = Rc::clone(&targets);
    let tearing = Handler::new(move |shared: &mut Shared<Workbench>| {
        if let Some(ProjectDrag(root)) = take_drag_payload() {
            frame::detach(shared, frame, root);
        }
    });
    let tree = list(items)
        .selected(selected)
        .on_select(move |workbench: &mut Workbench, index: usize| {
            pick(workbench, frame, targets.get(index).cloned());
        })
        .reorders(move |index| lift(&lifting, index))
        .on_reorder(move |workbench: &mut Workbench, reordered: Reordered| {
            reorder(workbench, &reordering, reordered);
        })
        .on_pointer(move |event, ctx, _| {
            if let Event::DragEnded(end) = event {
                ended(*end, ctx, &tearing);
            }
            false
        })
        .place(&here.places().threads)
        .fill();
    motion::swap(
        TREE,
        drop_zone(tree)
            .content_first(true)
            .accepts(|offer: &DragOffer| Transfer::accepts(GROUP, offer))
            .on_drop(
                move |workbench: &mut Workbench, _: DragOffer, _: DragAction| {
                    match take_drag_payload::<ProjectDrag>() {
                        Some(ProjectDrag(root)) => workbench.take_over(frame, root),
                        None => skip_view(),
                    }
                },
            )
            .fill(),
    )
}

fn lift(targets: &[Target], index: usize) -> Option<Lift> {
    let rows_where = |kind: fn(&Target) -> bool| {
        targets
            .iter()
            .enumerate()
            .filter(move |(_, target)| kind(target))
            .map(|(at, _)| at)
    };
    let next_where = |kind: fn(&Target) -> bool| {
        rows_where(kind)
            .find(|row| *row > index)
            .unwrap_or(targets.len())
    };
    match targets.get(index)? {
        Target::Section => {
            let heads = rows_where(Target::is_section);
            let first = heads.clone().next()?;
            let contents = rows_where(|target| !target.is_section()).filter(|row| *row > first);
            Some(
                Lift::new(
                    index..next_where(Target::is_section),
                    heads.chain([targets.len()]),
                )
                .folding(contents),
            )
        }
        Target::Pinned(_) => {
            let pins = rows_where(Target::is_pinned);
            let end = pins.clone().next_back()? + 1;
            Some(Lift::new(index..index + 1, pins.chain([end])))
        }
        Target::Project(root) => {
            let heads = rows_where(Target::is_project);
            let section_end = next_where(Target::is_section);
            let end = next_where(Target::is_project).min(section_end);
            Some(
                Lift::new(index..end, heads.chain([section_end]))
                    .offer(Transfer::offer(GROUP, &labels::file_name(root)))
                    .carrying(ProjectDrag(root.clone())),
            )
        }
        Target::Thread(_) | Target::Extent(..) | Target::Library(_) | Target::Nothing => None,
    }
}

fn reorder(workbench: &mut Workbench, targets: &[Target], Reordered { rows, before }: Reordered) {
    match (targets.get(rows.start), targets.get(before)) {
        (Some(Target::Section), _) => workbench.swap_sections(),
        (Some(Target::Pinned(pin)), Some(Target::Pinned(next))) => {
            workbench.move_pin(pin, Some(next));
        }
        (Some(Target::Pinned(pin)), _) => workbench.move_pin(pin, None),
        (Some(Target::Project(root)), Some(Target::Project(next))) => {
            workbench.move_project(root, Some(next));
        }
        (Some(Target::Project(root)), _) => workbench.move_project(root, None),
        _ => skip_view(),
    }
}

fn ended(end: DragEnd, ctx: &mut EventCtx<'_>, tearing: &Handler) {
    match end {
        DragEnd::Nowhere if has_drag_payload() => {
            ctx.call(tearing, ());
        }
        DragEnd::Nowhere | DragEnd::Landed(_) => {}
        DragEnd::Aborted => clear_drag_payload(),
    }
}

fn swapping(sections: [Realm; 2], realm: Realm) -> [MenuItem; 2] {
    let at = usize::from(sections[0] != realm);
    shifting(&sections, at, |workbench, _| workbench.swap_sections())
}

fn chats(tree: &mut Tree, workbench: &Workbench, here: &Project, frame: FrameId) {
    let Some(root) = chat_root() else {
        return;
    };
    let sections = workbench.sections();
    tree.push(
        list_header(tr!("ade.chats.title"))
            .keyed(("ade-shelf-section", Realm::Chat))
            .on_action(
                MaterialSymbol::ADD,
                Tooltip::new(tr!("ade.chats.new")).shortcut(frame::new_chat_shortcut()),
                move |workbench: &mut Workbench| workbench.begin_chat(frame),
            )
            .action_always_shown()
            .menu(move || {
                let [up, down] = swapping(sections, Realm::Chat);
                vec![
                    menu_item(tr!("ade.chats.new"))
                        .icon(MaterialSymbol::ADD)
                        .shortcut(frame::new_chat_shortcut().to_string())
                        .on_press(move |workbench: &mut Workbench| workbench.begin_chat(frame)),
                    menu_item(tr!("ade.chats.all"))
                        .icon(MaterialSymbol::SEARCH)
                        .on_press(move |workbench: &mut Workbench| {
                            workbench.open_library(frame, root.to_owned());
                        }),
                    menu_separator(),
                    up,
                    down,
                ]
            }),
        Target::Section,
    );
    contents(tree, workbench, here, frame, root);
}

fn projects(tree: &mut Tree, workbench: &Workbench, here: &Project, frame: FrameId) {
    let sections = workbench.sections();
    tree.push(
        list_header(tr!("ade.shelf.projects"))
            .keyed(("ade-shelf-section", Realm::Project))
            .on_action(
                MaterialSymbol::CREATE_NEW_FOLDER,
                Tooltip::new(tr!("ade.shelf.add")).shortcut(frame::choose_folder_shortcut()),
                move || frame::choose_folder(frame),
            )
            .action_always_shown()
            .menu(move || {
                let [up, down] = swapping(sections, Realm::Project);
                vec![
                    menu_item(tr!("ade.shelf.add"))
                        .icon(MaterialSymbol::CREATE_NEW_FOLDER)
                        .shortcut(frame::choose_folder_shortcut().to_string())
                        .on_press(move || frame::choose_folder(frame)),
                    menu_separator(),
                    up,
                    down,
                ]
            }),
        Target::Section,
    );
    let shelf: Rc<[PathBuf]> = workbench.shelf().into();
    for at in 0..shelf.len() {
        grow(tree, workbench, here, frame, &shelf, at);
    }
}

fn pinned(tree: &mut Tree, workbench: &Workbench, here: &Project, frame: FrameId) {
    let lines: Vec<(&Pin, Line<'_>, Option<ProjectId>)> = workbench
        .pinned()
        .iter()
        .filter_map(|pin| {
            let (line, live) = pinned_line(workbench, pin)?;
            Some((pin, line, live))
        })
        .collect();
    if lines.is_empty() {
        return;
    }
    let shown: Rc<[Pin]> = lines.iter().map(|(pin, _, _)| (*pin).clone()).collect();
    tree.push(
        list_header(tr!("ade.shelf.pinned")).keyed("ade-shelf-pinned"),
        Target::Nothing,
    );
    for (at, (pin, line, live)) in lines.iter().enumerate() {
        if here.root() == pin.project && here.open_thread() == pin.thread {
            tree.selected = Some(tree.items.len());
        }
        tree.push(
            pinned_row(line, pin, *live, frame, &shown, at),
            Target::Pinned((*pin).clone()),
        );
    }
}

fn pinned_line<'a>(workbench: &'a Workbench, pin: &Pin) -> Option<(Line<'a>, Option<ProjectId>)> {
    match workbench.live(&pin.project) {
        Some(id) => Some((workbench.project(id)?.line(&pin.thread)?, Some(id))),
        None => workbench
            .glance(&pin.project)?
            .iter()
            .find(|summary| summary.id() == pin.thread)
            .map(|summary| (resting(summary), None)),
    }
}

fn pinned_row(
    line: &Line<'_>,
    pin: &Pin,
    live: Option<ProjectId>,
    frame: FrameId,
    shown: &Rc<[Pin]>,
    at: usize,
) -> ListItem {
    let named: Rc<str> = line.thread.title().into();
    let unpinning = pin.clone();
    let menu_pin = pin.clone();
    let shown = Rc::clone(shown);
    let item = list_item(title(&pin.project, line.thread))
        .keyed(pin)
        .trailing(name_of(&pin.project))
        .on_action(
            MaterialSymbol::KEEP_OFF,
            tr!("ade.shelf.unpin"),
            move |workbench: &mut Workbench| {
                workbench.unpin(&unpinning);
            },
        )
        .menu(move || {
            let mut items = pinned_menu(&menu_pin, live, &shown, at);
            if live.is_some() {
                items.insert(1, renaming(&menu_pin, frame, &named));
            }
            items
        });
    marked(
        item,
        line.standing,
        resting_symbol(&pin.project, line.thread),
    )
}

fn pinned_menu(pin: &Pin, live: Option<ProjectId>, shown: &[Pin], at: usize) -> Vec<MenuItem> {
    let moving = pin.clone();
    let [up, down] = shifting(shown, at, move |workbench, before| {
        workbench.move_pin(&moving, before);
    });
    let mut items = vec![pinning(pin, true), up, down];
    if live.is_some() {
        items.extend([menu_separator(), deleting(pin)]);
    }
    items
}

fn grow(
    tree: &mut Tree,
    workbench: &Workbench,
    here: &Project,
    frame: FrameId,
    shelf: &Rc<[PathBuf]>,
    at: usize,
) {
    let root = &shelf[at];
    let live = workbench.live(root);
    let project = live.and_then(|id| workbench.project(id));
    let current = here.root() == root.as_path();
    let folded = workbench.is_folded(root);
    let standing = match project {
        Some(project) => project.standing(),
        None => workbench
            .glance(root)
            .into_iter()
            .flatten()
            .map(|summary| Standing::from(summary.unseen()))
            .max()
            .unwrap_or_default(),
    };
    tree.push(
        header(shelf, at, frame, current, folded, standing),
        Target::Project(root.clone()),
    );
    if !folded {
        contents(tree, workbench, here, frame, root);
    }
}

fn contents(tree: &mut Tree, workbench: &Workbench, here: &Project, frame: FrameId, root: &Path) {
    let Some(mut listed) = lines(workbench, root) else {
        tree.push(reading(root), Target::Nothing);
        return;
    };
    if listed.is_empty() {
        tree.push(empty(root), Target::Nothing);
        return;
    }
    listed.retain(|line| !workbench.is_pinned(root, line.thread.id()));
    let group = Group {
        root,
        frame,
        live: workbench.live(root),
        open: (here.root() == root).then(|| here.open_thread()),
        extent: workbench.extent(root),
    };
    threads(tree, &group, &listed);
}

pub(super) fn lines<'a>(workbench: &'a Workbench, root: &Path) -> Option<Vec<Line<'a>>> {
    match workbench.live(root).and_then(|id| workbench.project(id)) {
        Some(project) => project.lines(),
        None => workbench
            .glance(root)
            .map(|listed| listed.iter().map(resting).collect()),
    }
}

struct Group<'a> {
    root: &'a Path,
    frame: FrameId,
    live: Option<ProjectId>,
    open: Option<&'a str>,
    extent: Extent,
}

fn depth_in(root: &Path) -> usize {
    match Realm::of(root) {
        Realm::Chat => 0,
        Realm::Project => 1,
    }
}

fn threads(tree: &mut Tree, group: &Group<'_>, lines: &[Line<'_>]) {
    let Group {
        root,
        frame,
        live,
        open,
        extent,
    } = *group;
    let is_open = |line: &Line<'_>| open == Some(line.thread.id());
    let excerpt = Excerpt::of(lines.len(), extent, |row| {
        is_open(&lines[row]) || lines[row].standing != Standing::Settled
    });
    for line in excerpt.shown().iter().map(|row| &lines[*row]) {
        if is_open(line) {
            tree.selected = Some(tree.items.len());
        }
        let pin = pin_of(root, line.thread);
        tree.push(thread(line, &pin, live, frame), Target::Thread(pin));
    }
    match extent {
        Extent::Few if excerpt.hidden() > 0 => tree.push(
            extending(root, Extent::More, tr!("ade.shelf.more"))
                .trailing(excerpt.hidden().to_string()),
            Target::Extent(root.to_owned(), Extent::More),
        ),
        Extent::Few => {}
        Extent::More => {
            if excerpt.hidden() > 0 {
                tree.push(
                    list_item(match Realm::of(root) {
                        Realm::Chat => tr!("ade.chats.all"),
                        Realm::Project => tr!("ade.shelf.all"),
                    })
                    .keyed(("ade-shelf-all", root))
                    .depth(depth_in(root))
                    .icon(MaterialSymbol::SEARCH)
                    .trailing(lines.len().to_string()),
                    Target::Library(root.to_owned()),
                );
            }
            tree.push(
                extending(root, Extent::Few, tr!("ade.shelf.fewer")),
                Target::Extent(root.to_owned(), Extent::Few),
            );
        }
    }
}

fn extending(root: &Path, extent: Extent, label: Label) -> ListItem {
    let symbol = match extent {
        Extent::Few => MaterialSymbol::UNFOLD_LESS,
        Extent::More => MaterialSymbol::UNFOLD_MORE,
    };
    list_item(label)
        .keyed(("ade-shelf-extent", root))
        .depth(depth_in(root))
        .icon(symbol)
}

fn header(
    shelf: &Rc<[PathBuf]>,
    at: usize,
    frame: FrameId,
    current: bool,
    folded: bool,
    standing: Standing,
) -> ListItem {
    let root = &shelf[at];
    let folding = root.clone();
    let beginning = root.clone();
    let menu_shelf = Rc::clone(shelf);
    let item = list_item(labels::file_name(root))
        .keyed(("ade-shelf-project", root))
        .expanded(!folded)
        .on_expand(move |workbench: &mut Workbench| workbench.fold(&folding, !folded))
        .on_action(
            MaterialSymbol::ADD,
            tr!("ade.shelf.new-thread"),
            move |workbench: &mut Workbench| {
                workbench.begin_in(frame, beginning.clone());
            },
        )
        .action_always_shown()
        .menu(move || menu(&menu_shelf, at, frame));
    let resting = match current {
        true => MaterialSymbol::FOLDER_OPEN,
        false => MaterialSymbol::FOLDER,
    };
    marked(item, standing, resting)
}

pub(super) fn marked(item: ListItem, standing: Standing, resting: MaterialSymbol) -> ListItem {
    match standing {
        Standing::Asking => item.icon(MaterialSymbol::HELP).tint(palette().warning),
        Standing::Working => item.busy(true),
        Standing::Failed => item.icon(MaterialSymbol::ERROR).tint(palette().danger),
        Standing::Finished => item.unread(true),
        Standing::Commands => item.icon(MaterialSymbol::TERMINAL),
        Standing::Settled => item.icon(resting),
    }
}

fn menu(shelf: &[PathBuf], at: usize, frame: FrameId) -> Vec<MenuItem> {
    let root = &shelf[at];
    let beginning = root.clone();
    let detaching = root.clone();
    let searching = root.clone();
    let forgetting = root.clone();
    let moving = root.clone();
    let [up, down] = shifting(shelf, at, move |workbench, before| {
        workbench.move_project(&moving, before.map(PathBuf::as_path));
    });
    vec![
        menu_item(tr!("ade.shelf.new-thread"))
            .icon(MaterialSymbol::ADD)
            .on_press(move |workbench: &mut Workbench| {
                workbench.begin_in(frame, beginning.clone());
            }),
        menu_item(tr!("ade.shelf.new-window"))
            .icon(MaterialSymbol::OPEN_IN_NEW)
            .on_press(move |shared: &mut Shared<Workbench>| {
                frame::detach(shared, frame, detaching.clone());
            }),
        menu_item(tr!("ade.shelf.all"))
            .icon(MaterialSymbol::SEARCH)
            .on_press(move |workbench: &mut Workbench| {
                workbench.open_library(frame, searching.clone());
            }),
        menu_separator(),
        up,
        down,
        menu_separator(),
        menu_item(tr!("ade.shelf.remove"))
            .icon(MaterialSymbol::CLOSE)
            .on_press(move |workbench: &mut Workbench| workbench.forget(&forgetting)),
    ]
}

fn shifting<T: Clone + 'static>(
    listed: &[T],
    at: usize,
    apply: impl Fn(&mut Workbench, Option<&T>) + 'static,
) -> [MenuItem; 2] {
    let apply = Rc::new(apply);
    let item = |label: Label, symbol: MaterialSymbol, shift: Shift| {
        let before = shifted(listed, at, shift);
        let apply = Rc::clone(&apply);
        menu_item(label)
            .icon(symbol)
            .enabled(before.is_some())
            .on_press(move |workbench: &mut Workbench| {
                if let Some(before) = &before {
                    apply(workbench, before.as_ref());
                }
            })
    };
    [
        item(
            tr!("ade.shelf.move-up"),
            MaterialSymbol::ARROW_UPWARD,
            Shift::Up,
        ),
        item(
            tr!("ade.shelf.move-down"),
            MaterialSymbol::ARROW_DOWNWARD,
            Shift::Down,
        ),
    ]
}

fn shifted<T: Clone>(listed: &[T], at: usize, shift: Shift) -> Option<Option<T>> {
    match shift {
        Shift::Up => at.checked_sub(1).map(|above| listed.get(above).cloned()),
        Shift::Down => (at + 1 < listed.len()).then(|| listed.get(at + 2).cloned()),
    }
}

fn resting(summary: &Summary) -> Line<'_> {
    Line {
        thread: summary,
        standing: Standing::from(summary.unseen()),
    }
}

pub(super) fn pin_of(root: &Path, summary: &Summary) -> Pin {
    Pin {
        project: root.to_owned(),
        thread: summary.id().to_owned(),
    }
}

pub(super) fn title(root: &Path, summary: &Summary) -> Label {
    match (summary.title(), Realm::of(root)) {
        ("", Realm::Chat) => tr!("ade.chats.new"),
        ("", Realm::Project) => tr!("ade.sidebar.untitled"),
        (title, _) => Label::from(title),
    }
}

pub(super) fn resting_symbol(root: &Path, summary: &Summary) -> MaterialSymbol {
    match (Realm::of(root), summary.worktree()) {
        (Realm::Project, Some(_)) => MaterialSymbol::CALL_SPLIT,
        (Realm::Project, None) | (Realm::Chat, _) => MaterialSymbol::CHAT_BUBBLE,
    }
}

fn thread(line: &Line<'_>, pin: &Pin, live: Option<ProjectId>, frame: FrameId) -> ListItem {
    let named: Rc<str> = line.thread.title().into();
    let item = list_item(title(&pin.project, line.thread))
        .keyed(pin)
        .depth(depth_in(&pin.project))
        .trailing(labels::time_ago(line.thread.sent_at()));
    let item = match live {
        Some(_) => {
            let doomed = pin.clone();
            item.on_action(
                MaterialSymbol::DELETE,
                tr!("ade.shelf.delete"),
                move |workbench: &mut Workbench| workbench.delete([doomed.clone()]),
            )
        }
        None => item,
    };
    let menu_pin = pin.clone();
    let item = item.menu(move || thread_menu(&menu_pin, live, frame, &named));
    marked(
        item,
        line.standing,
        resting_symbol(&pin.project, line.thread),
    )
}

pub(super) fn pinning(pin: &Pin, is_pinned: bool) -> MenuItem {
    let pin = pin.clone();
    match is_pinned {
        true => menu_item(tr!("ade.shelf.unpin"))
            .icon(MaterialSymbol::KEEP_OFF)
            .on_press(move |workbench: &mut Workbench| workbench.unpin(&pin)),
        false => menu_item(tr!("ade.shelf.pin"))
            .icon(MaterialSymbol::KEEP)
            .on_press(move |workbench: &mut Workbench| workbench.pin(pin.clone())),
    }
}

pub(super) fn renaming(pin: &Pin, frame: FrameId, named: &Rc<str>) -> MenuItem {
    let (pin, named) = (pin.clone(), Rc::clone(named));
    menu_item(tr!("ade.shelf.rename"))
        .icon(MaterialSymbol::EDIT)
        .on_press(move |workbench: &mut Workbench| {
            workbench.open_renaming(frame, pin.clone(), &named);
        })
}

fn thread_menu(
    pin: &Pin,
    live: Option<ProjectId>,
    frame: FrameId,
    named: &Rc<str>,
) -> Vec<MenuItem> {
    let mut items = vec![pinning(pin, false)];
    if live.is_some() {
        items.extend([renaming(pin, frame, named), menu_separator(), deleting(pin)]);
    }
    items
}

fn deleting(pin: &Pin) -> MenuItem {
    let doomed = pin.clone();
    menu_item(tr!("ade.shelf.delete"))
        .icon(MaterialSymbol::DELETE)
        .on_press(move |workbench: &mut Workbench| workbench.delete([doomed.clone()]))
}

fn reading(root: &Path) -> ListItem {
    list_item(match Realm::of(root) {
        Realm::Chat => tr!("ade.chats.reading"),
        Realm::Project => tr!("ade.sidebar.reading"),
    })
    .keyed(("ade-shelf-reading", root))
    .depth(depth_in(root))
    .enabled(false)
}

fn empty(root: &Path) -> ListItem {
    list_item(match Realm::of(root) {
        Realm::Chat => tr!("ade.chats.none"),
        Realm::Project => tr!("ade.sidebar.no-threads"),
    })
    .keyed(("ade-shelf-empty", root))
    .depth(depth_in(root))
    .enabled(false)
}

fn pick(workbench: &mut Workbench, frame: FrameId, target: Option<Target>) {
    match target {
        Some(Target::Thread(pin) | Target::Pinned(pin)) => choose(workbench, frame, pin),
        Some(Target::Project(root)) if scope_key::<ProjectId>() != workbench.live(&root) => {
            workbench.show(frame, root);
        }
        Some(Target::Project(_)) if library::is_shown(workbench, frame) => {
            workbench.close_library(frame);
        }
        Some(Target::Extent(root, extent)) => workbench.extend(root, extent),
        Some(Target::Library(root)) => workbench.open_library(frame, root),
        Some(Target::Section | Target::Project(_) | Target::Nothing) | None => skip_view(),
    }
}

pub(super) fn choose(workbench: &mut Workbench, frame: FrameId, pin: Pin) {
    workbench.close_library(frame);
    let here = scope_key::<ProjectId>();
    match here.is_some() && here == workbench.live(&pin.project) {
        true => {
            workbench.work_here(|project, setup| project.choose(pin.thread, setup));
        }
        false => workbench.choose_in(frame, pin.project, pin.thread),
    }
}

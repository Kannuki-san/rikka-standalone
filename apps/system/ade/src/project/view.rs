use ade_chat::{Transcript, transcript};
use ade_thread::Thread;
use rikka_app::prelude::*;
use rikka_input::Chord;
use rikka_types::{Key, Modifiers};
use rikka_ui::search::{Action, Step};
use rikka_widgets::{column, find_bar, find_mark, row};

use crate::caption_button::caption_button;
use crate::frame;
use crate::labels;
use crate::project::act::act;
use crate::project::chat::AdeChat;
use crate::project::realm::{Lifetime, Realm};
use crate::project::runner::Runner;
use crate::project::state::Project;
use crate::project::tab::Tab;
use crate::project::terminal::Terminal;
use crate::project::{composer, file, git, library, palette, renaming, screens, sidebar};
use crate::workbench::{FrameId, Workbench};

const FIND: &str = "ade-conversation-find";
const PALETTE: &str = "ade-palette-mark";
const PALETTE_SHOWN: &str = "ade-palette";
const RENAMING_SHOWN: &str = "ade-renaming";
const PALETTE_INSET: f32 = 24.0;
const PALETTE_DROP: f32 = 72.0;
const TOOL_DETAILS: Key = Key::Char('o');

pub(crate) fn view(frame: FrameId) -> impl View {
    let screens_shortcut = screens::shortcut();
    let chat_shortcut = frame::new_chat_shortcut();
    let folder_shortcut = frame::choose_folder_shortcut();
    let body = column! {
        row! {
            spacer()
                .width(palette::WIDTH + PALETTE_INSET)
                .height(0.0)
                .build()
                .keyed(PALETTE);
        }
        .justify(Justify::Center)
        .fill_width();
        row! {
            component_with(|workbench: &Workbench| workbench, frame, sidebar::beside);
            component_with(|workbench: &Workbench| workbench, frame, stage);
        }
        .grow(1.0)
        .fill_width();
        component(|project: &Project| project, summoned_palette);
        component_with(|workbench: &Workbench| workbench, frame, summoned_renaming);
    }
    .fill();
    container(body)
        .on_chord(
            Key::Char('p'),
            Modifiers::CONTROL,
            act(|project| project.summon_palette()),
        )
        .on_chord(
            Key::Char('e'),
            Modifiers::CONTROL | Modifiers::SHIFT,
            act(|project| project.turn_to(Tab::Files)),
        )
        .on_chord(
            Key::Char('n'),
            Modifiers::CONTROL,
            move |workbench: &mut Workbench| workbench.begin_here(frame),
        )
        .on_chord(
            Key::Char('b'),
            Modifiers::CONTROL,
            |workbench: &mut Workbench| workbench.toggle_sidebar(),
        )
        .on_chord(
            screens_shortcut.key(),
            screens_shortcut.modifiers(),
            act(Project::toggle_screens),
        )
        .on_chord(
            chat_shortcut.key(),
            chat_shortcut.modifiers(),
            move |workbench: &mut Workbench| workbench.begin_chat(frame),
        )
        .on_chord(
            folder_shortcut.key(),
            folder_shortcut.modifiers(),
            move || frame::choose_folder(frame),
        )
        .on_chord(
            TOOL_DETAILS,
            Modifiers::CONTROL,
            |workbench: &mut Workbench| workbench.toggle_tool_details(),
        )
        .fill()
}

fn summoned_palette(project: &Project) -> Option<Element> {
    Some(dropped(PALETTE_SHOWN, palette::view(project.palette()?)))
}

fn dropped(name: &'static str, panel: Element) -> Element {
    panel
        .keyed(name)
        .anchored(Anchor::new(PALETTE, AnchorEdge::BelowStart).offset(0.0, PALETTE_DROP))
}

fn summoned_renaming(workbench: &Workbench, frame: &FrameId) -> Option<Element> {
    let summoned = workbench.renaming(*frame)?;
    Some(dropped(RENAMING_SHOWN, renaming::view(summoned, *frame)))
}

pub(crate) fn tool_details_toggle(workbench: &Workbench) -> impl View {
    let shown = workbench.shows_tool_details();
    let (symbol, label) = match shown {
        true => (MaterialSymbol::UNFOLD_LESS, tr!("ade.tool-details.hide")),
        false => (MaterialSymbol::UNFOLD_MORE, tr!("ade.tool-details.show")),
    };
    caption_button(
        symbol,
        Tooltip::new(label).shortcut(Chord::new(Modifiers::CONTROL, TOOL_DETAILS)),
        |workbench: &mut Workbench| workbench.toggle_tool_details(),
    )
}

fn uncovered(workbench: &Workbench, frame: FrameId) -> Option<&Project> {
    workbench
        .here()
        .filter(|_| !library::is_shown(workbench, frame))
}

pub(crate) fn heading(frame: FrameId) -> Element {
    component_with(
        |workbench: &Workbench| workbench,
        frame,
        |workbench: &Workbench, frame: &FrameId| {
            let heading = uncovered(workbench, *frame).and_then(Project::heading);
            container(heading.map(|heading| {
                motion::swap(heading.to_string(), text(heading).label().muted().no_wrap())
            }))
        },
    )
}

pub(crate) fn place(frame: FrameId) -> Element {
    component_with(
        |workbench: &Workbench| workbench,
        frame,
        |workbench: &Workbench, frame: &FrameId| {
            let place = uncovered(workbench, *frame).and_then(Project::place);
            container(place.map(|worktree| {
                motion::swap(
                    worktree.to_string(),
                    row! {
                        icon(MaterialSymbol::CHEVRON_RIGHT)
                            .extent(Length::px(14.0))
                            .color(palette().text_muted);
                        text(worktree).label().muted().no_wrap();
                    }
                    .gap(Space::SNUG)
                    .align_items(Align::Center),
                )
            }))
        },
    )
}

fn stage(workbench: &Workbench, frame: &FrameId) -> impl View {
    let (page, pane) = match library::is_shown(workbench, *frame) {
        true => (
            0usize,
            component_with(|workbench: &Workbench| workbench, *frame, library::page),
        ),
        false => (1, component(|project: &Project| project, desk)),
    };
    page_stack(page, pane).grow(1.0).fill_height()
}

fn desk(project: &Project) -> impl View {
    let (page, pane) = match screens::enlarged(project) {
        Some(exhibit) => (
            1usize,
            component_with(|project: &Project| project, exhibit, screens::whole),
        ),
        None => (
            0,
            component(|project: &Project| project, work_beside_screens),
        ),
    };
    page_stack(page, pane).grow(1.0).fill_height()
}

fn work_beside_screens(project: &Project) -> Element {
    screens::beside(project, component(|project: &Project| project, work))
}

fn work(project: &Project) -> impl View {
    let tab = project.tab();
    let editing = tab == Tab::Files && project.shown().viewer().shown().is_some();
    let (page, pane) = match (tab, editing) {
        (Tab::Git, _) => (2usize, component(|project: &Project| project, change)),
        (_, true) => (1, component(|project: &Project| project, file_pane)),
        _ => (0, component(|project: &Project| project, thread_pane)),
    };
    page_stack(page, pane).grow(1.0).fill_height()
}

fn change(project: &Project) -> impl View {
    let _minute = project.minute();
    git::change(project.shown().git(), project.places())
}

fn file_pane(project: &Project) -> Element {
    let workspace = project.shown();
    let Some(shown) = workspace.viewer().shown() else {
        return Element::empty();
    };
    let mut pane = container(file::page(
        workspace.viewer(),
        workspace.root(),
        workspace.git(),
    ))
    .on_command(
        Command::Close,
        act(|project| project.viewer(|viewer, git| viewer.close_active(git))),
    )
    .on_command(
        Command::NextTab,
        act(|project| project.viewer(|viewer, git| viewer.cycle(1, git))),
    )
    .on_command(
        Command::PreviousTab,
        act(|project| project.viewer(|viewer, git| viewer.cycle(-1, git))),
    )
    .on_command(
        Command::Save,
        act(|project| project.viewer(|viewer, _| viewer.save())),
    )
    .on_command(
        Command::Find,
        act(|project| project.viewer(|viewer, _| viewer.open_find(false))),
    )
    .on_command(
        Command::FindNext,
        act(|project| project.viewer(|viewer, _| viewer.find(Action::Step(Step::Next)))),
    )
    .on_command(
        Command::FindPrevious,
        act(|project| {
            project.viewer(|viewer, _| viewer.find(Action::Step(Step::Previous)));
        }),
    )
    .on_chord(
        Key::Char('h'),
        Modifiers::CONTROL,
        act(|project| project.viewer(|viewer, _| viewer.open_find(true))),
    );
    if shown.is_finding() {
        pane = pane.on_chord(
            Key::Escape,
            Modifiers::NONE,
            act(|project| project.viewer(|viewer, _| viewer.find(Action::Close))),
        );
    }
    pane.grow(1.0).fill_height().any()
}

fn thread_pane(project: &Project) -> impl View {
    let finding = project.transcript().finding();
    let work = column! {
        find_mark(FIND);
        component(|project: &Project| project, conversation);
        component(|workbench: &Workbench| workbench, composing);
        find_bar(finding.search())
            .anchored_to(FIND)
            .on_action(|transcript: &mut Transcript, action: Action| transcript.find(action));
    }
    .fill_height()
    .fill_width();

    let mut pane = container(work)
        .on_chord(
            Key::Char('t'),
            Modifiers::CONTROL,
            act(|project| project.raise_terminal(Terminal::toggle)),
        )
        .on_chord(
            Key::Char('t'),
            Modifiers::CONTROL | Modifiers::SHIFT,
            act(|project| project.raise_terminal(Terminal::fresh)),
        )
        .on_command(Command::Find, act(|project| project.open_find()))
        .on_command(
            Command::FindNext,
            act(|project| project.find(Action::Step(Step::Next))),
        )
        .on_command(
            Command::FindPrevious,
            act(|project| project.find(Action::Step(Step::Previous))),
        );
    if finding.is_open() {
        pane = pane.on_chord(
            Key::Escape,
            Modifiers::NONE,
            act(|project| project.find(Action::Close)),
        );
    }
    pane.grow(1.0).fill_height()
}

fn conversation(project: &Project) -> Element {
    let shown = project.transcript();
    transcript::<AdeChat, _>(shown, || match project.is_reading() {
        false => {
            let (symbol, message) = greeting(project);
            status_page(symbol, message).grow(1.0).fill_width().any()
        }
        true => container(spacer()).grow(1.0).fill_width().any(),
    })
}

fn greeting(project: &Project) -> (MaterialSymbol, Label) {
    match (project.realm(), project.lifetime()) {
        (Realm::Chat, Lifetime::Kept) => (MaterialSymbol::FORUM, tr!("ade.chats.start")),
        (Realm::Chat, Lifetime::Temporary) => (
            MaterialSymbol::CHAT_DASHED,
            tr!("ade.chats.temporary-start"),
        ),
        (Realm::Project, _) => (
            MaterialSymbol::FORUM,
            tr!(
                "ade.chat.start",
                project = &labels::file_name(&project.shown_root())
            ),
        ),
    }
}

fn composing(workbench: &Workbench) -> Element {
    let (Some(project), setup) = (workbench.here(), workbench.setup()) else {
        return Element::empty();
    };
    let runner = project.runner();
    let picking = project.picking_models();
    let panels = match picking.is_open() {
        true => project.models(&setup.llm).panels::<AdeChat>(picking),
        false => Vec::new(),
    };
    composer::view(composer::Composing {
        thread: project.open_thread(),
        placeholder: match project.realm() {
            Realm::Chat => tr!("ade.chats.placeholder"),
            Realm::Project => tr!("ade.chat.placeholder"),
        },
        draft: project.draft(),
        attached: project.attached(),
        model: setup
            .llm
            .model_of(project.thread().and_then(Thread::selection)),
        asking: runner.and_then(Runner::asking),
        offering: project.offering(),
        error_message: project.error_message(),
        jobs: runner.map(Runner::jobs).unwrap_or_default(),
        watching: runner.and_then(Runner::watching),
        waiting: runner.map(Runner::waiting).unwrap_or_default(),
        naming: project.naming(),
        panels,
        terminal: project.shell(),
    })
    .any()
}

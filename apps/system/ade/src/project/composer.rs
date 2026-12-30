use ade_chat::{AskForm, Composer, Offering, attach, context_fill, outgoing_message};
use ade_thread::{Attachment, Job, QueuedAsk, Summary, Thread};
use rikka_app::prelude::*;
use rikka_llm::{ModelInfo, Trouble};
use rikka_widgets::row;

use crate::project::act::act;
use crate::project::chat::AdeChat;
use crate::project::realm::{Lifetime, Realm};
use crate::project::runner::Runner;
use crate::project::state::Project;
use crate::project::terminal::{self, Terminal};
use crate::project::worktree;
use crate::workbench::Workbench;

const MODELS: f32 = 260.0;
const WORKTREE: &str = "ade-composer-worktree";
const GAUGE: &str = "ade-composer-gauge";
const LIFETIME: &str = "ade-composer-lifetime";
const GLYPH: f32 = 18.0;

const NAMING: usize = 2;

const SHELL: usize = 3;

pub(super) struct Composing<'a> {
    pub(super) thread: &'a str,
    pub(super) placeholder: Label,
    pub(super) draft: &'a TextDocument,
    pub(super) attached: &'a [Attachment],
    pub(super) model: Option<&'a ModelInfo>,
    pub(super) asking: Option<&'a AskForm>,
    pub(super) offering: Option<&'a Offering>,
    pub(super) error_message: Option<&'a Trouble>,
    pub(super) jobs: &'a [Job],
    pub(super) watching: Option<u64>,
    pub(super) waiting: &'a [QueuedAsk],
    pub(super) naming: Option<worktree::Naming<'a>>,
    pub(super) panel: Option<Element>,
    pub(super) terminal: Option<&'a Terminal>,
}

pub(super) fn view(composing: Composing<'_>) -> impl View {
    let mut composer = Composer::<AdeChat>::new(
        composing.draft,
        component(|workbench: &Workbench| workbench, controls),
    )
    .thread(composing.thread)
    .placeholder(composing.placeholder)
    .attached(composing.attached)
    .model(composing.model)
    .asking(composing.asking)
    .offering(composing.offering)
    .error(composing.error_message)
    .jobs(composing.jobs, composing.watching)
    .waiting(composing.waiting)
    .panel(composing.panel);
    match (&composing.naming, composing.terminal) {
        (Some(naming), _) => composer = composer.instead(NAMING, worktree::form(naming)),
        (None, Some(terminal)) if terminal.is_shown() => {
            composer = composer.instead(SHELL, terminal::view(terminal));
        }
        _ => {}
    }
    composer.view()
}

fn lifetime_toggle(project: &Project) -> Option<Element> {
    let is_temporary = project.lifetime() == Lifetime::Temporary;
    if project.realm() != Realm::Chat || !(is_temporary || project.is_blank_chat()) {
        return None;
    }
    let face = row! {
        icon(MaterialSymbol::CHAT_DASHED).extent(Length::px(GLYPH));
        if is_temporary {
            text(tr!("ade.chats.temporary")).label();
        }
    }
    .gap(Space::TIGHT)
    .align_items(Align::Center);
    let toggle = match is_temporary {
        true => button(face).secondary(),
        false => button(face).icon_only().ghost(),
    }
    .small()
    .on_press(act(Project::toggle_lifetime))
    .tooltip(tr!("ade.chats.temporary-start"));
    Some(motion::swap((LIFETIME, is_temporary), toggle))
}

fn controls(workbench: &Workbench) -> Element {
    let (Some(project), setup) = (workbench.here(), workbench.setup()) else {
        return Element::empty();
    };
    let selection = project.thread().and_then(Thread::selection);
    let runner = project.runner();
    let watching = runner.and_then(Runner::watching).is_some();
    let offers = project.offers();
    let models = project.models(&setup.llm);
    let gauge = match runner.filter(|_| watching).and_then(Runner::hand) {
        Some(hand) => hand
            .model()
            .and_then(|model| context_fill(runner.map_or(0, Runner::shown_filled), model)),
        None => setup.llm.model_of(selection).and_then(|model| {
            context_fill(project.summary().map_or(0, Summary::context_tokens), model)
        }),
    };
    row! {
        attach::<AdeChat>(project.open_thread(), !watching);
        if !models.is_empty() {
            models.trigger::<AdeChat>(project.picking_models(), MODELS);
        }
        if let Some(choosing) = project.choosing(&offers).as_ref() {
            motion::swap(WORKTREE, worktree::picker(choosing));
        }
        lifetime_toggle(project);
        spacer().grow(1.0);
        gauge.map(|gauge| container(motion::swap(GAUGE, gauge)).shrink(0.0));
        container(outgoing_message::<AdeChat>(
            runner.is_some_and(Runner::is_shown_running),
            project.draft(),
            !project.attached().is_empty(),
            project.is_sending() || watching,
        ))
        .shrink(0.0);
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
    .shrink(0.0)
    .fill_width()
    .build()
}

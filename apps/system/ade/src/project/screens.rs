use ade_browser::Browser;
use ade_computer::Status;
use ade_stage::{Handover, OpenedApp, Stage};
use rikka_app::prelude::*;
use rikka_embed::embed_view;
use rikka_input::Chord;
use rikka_widgets::{column, row, split};

use crate::caption_button::caption_button;
use crate::notice::notice;
use crate::project::act::{act, given};
use crate::project::outside::open_outside;
use crate::project::runner::Runner;
use crate::project::state::Project;
use crate::project::{QUIET, browsing, machine};
use crate::workbench::Workbench;

pub(crate) const CANVAS: (u32, u32) = (1280, 720);
const PROPORTION: f32 = CANVAS.0 as f32 / CANVAS.1 as f32;
const LEAST_WORK: f32 = 320.0;
const LEAST_PANEL: f32 = 280.0;
const HEADER: f32 = 36.0;
const GLYPH: f32 = 14.0;
const TOOL: f32 = 16.0;
const SPINNER: f32 = 18.0;
const PANEL: &str = "ade-screens";
const PANEL_TOGGLE: &str = "ade-screens-toggle";
const OPENING: &str = "ade-screens-opening";
const HELD_BACK: &str = "ade-screens-held-back";
const WORK_SHARE: &str = "ade-screens-work-share";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Exhibit {
    Computer,
    Browser,
    App(u64),
}

#[derive(Debug)]
pub(crate) struct Lineup {
    pub(crate) exhibits: Vec<Exhibit>,
    pub(crate) newest: Option<Exhibit>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Extent {
    #[default]
    Beside,
    Hidden,
    Whole(Exhibit),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum HeldBack {
    Empty,
    Unsaved,
    Failed(String),
}

#[derive(Debug, Default)]
pub(crate) struct Screens {
    extent: Extent,
    arrived: Option<Exhibit>,
    held_back: Option<(u64, HeldBack)>,
}

impl Screens {
    fn follow(&mut self, lineup: &Lineup) {
        if let Extent::Whole(exhibit) = self.extent
            && !lineup.exhibits.contains(&exhibit)
        {
            self.extent = Extent::Beside;
        }
        if lineup.newest.is_some() {
            self.arrived = lineup.newest;
            if self.is_hidden() {
                self.extent = Extent::Beside;
            }
        }
    }

    fn arrange(&mut self, extent: Extent) {
        self.extent = extent;
        self.arrived = None;
    }

    fn is_hidden(&self) -> bool {
        self.extent == Extent::Hidden
    }

    pub(super) fn is_whole(&self) -> bool {
        matches!(self.extent, Extent::Whole(_))
    }

    pub(super) fn stand_beside(&mut self) {
        self.arrange(Extent::Beside);
    }

    pub(super) fn leave_thread(&mut self) {
        self.arrived = None;
        self.held_back = None;
    }
}

fn is_present(project: &Project) -> bool {
    project
        .runner()
        .is_some_and(|runner| !runner.exhibits().is_empty())
}

pub(super) fn enlarged(project: &Project) -> Option<Exhibit> {
    let Extent::Whole(exhibit) = project.screens().extent else {
        return None;
    };
    project
        .runner()?
        .exhibits()
        .contains(&exhibit)
        .then_some(exhibit)
}

pub(super) fn beside(project: &Project, work: impl View) -> Element {
    let shown = is_present(project) && !project.screens().is_hidden();
    let share = project.work_share().clone();
    split(
        Axis::Horizontal,
        &share,
        work,
        match shown {
            true => component(|project: &Project| project, panel)
                .keyed(PANEL)
                .transition(slide(Edge::Trailing)),
            false => Element::empty(),
        },
    )
    .min_first(LEAST_WORK)
    .min_second(LEAST_PANEL)
    .fold_second(!shown)
    .on_resize(move |ratio: f32| {
        share.set(ratio);
        after_keyed(WORK_SHARE, QUIET, Workbench::keep_work_share);
        skip_view();
    })
    .grow(1.0)
    .fill_height()
    .any()
}

fn panel(project: &Project) -> Element {
    let Some(runner) = project.runner() else {
        return Element::empty();
    };
    let thread = project.open_thread();
    let arrived = project.screens().arrived;
    let cards: Vec<Element> = runner
        .exhibits()
        .iter()
        .map(|exhibit| {
            container(component_with(|project: &Project| project, *exhibit, card))
                .reveal((arrived == Some(*exhibit)).then_some(Reveal::Start))
                .fill_width()
                .any()
                .keyed((thread, *exhibit))
                .transition(wipe(Wipe::Down))
        })
        .collect();
    scrollable(
        column! {
            for card in cards {
                card;
            }
        }
        .gap(Space::SNUG)
        .padding(Space::SNUG)
        .fill_width(),
    )
    .shows(thread)
    .place(&project.places().screens)
    .fill()
    .any()
}

fn card(project: &Project, exhibit: &Exhibit) -> Element {
    let exhibit = *exhibit;
    let Some(runner) = project.runner() else {
        return Element::empty();
    };
    let widen = tool(
        MaterialSymbol::OPEN_IN_FULL,
        tr!("ade.screens.widen"),
        move |project| project.screens_mut().arrange(Extent::Whole(exhibit)),
    );
    container(
        column! {
            header(runner, exhibit, widen);
            held_back(project.screens(), runner, exhibit);
            body(runner, exhibit);
        }
        .fill_width(),
    )
    .surface()
    .border(1.0, palette().outline)
    .clip_content()
    .fill_width()
    .any()
}

pub(super) fn whole(project: &Project, exhibit: &Exhibit) -> Element {
    let Some(runner) = project.runner() else {
        return Element::empty();
    };
    let narrow = tool(
        MaterialSymbol::CLOSE_FULLSCREEN,
        tr!("ade.screens.narrow"),
        |project| project.screens_mut().stand_beside(),
    );
    column! {
        header(runner, *exhibit, narrow);
        held_back(project.screens(), runner, *exhibit);
        column! {
            body(runner, *exhibit);
        }
        .justify(Justify::Center)
        .grow(1.0)
        .fill_width();
    }
    .fill()
    .any()
}

pub(super) fn frame(screen: impl View) -> Container {
    container(screen)
        .fill_width()
        .aspect_ratio(PROPORTION)
        .align_self(Align::Center)
}

pub(super) fn shortcut() -> Chord {
    Chord::new(Modifiers::CONTROL | Modifiers::ALT, Key::Char('b'))
}

pub(crate) fn toggle() -> Element {
    component(
        |project: &Project| project,
        |project: &Project| {
            container(
                is_present(project).then(|| {
                    motion::mark(PANEL_TOGGLE, toggle_button(project.screens().is_hidden()))
                }),
            )
        },
    )
}

fn toggle_button(hidden: bool) -> Element {
    let (symbol, label) = match hidden {
        true => (MaterialSymbol::RIGHT_PANEL_OPEN, tr!("ade.screens.show")),
        false => (MaterialSymbol::RIGHT_PANEL_CLOSE, tr!("ade.screens.hide")),
    };
    caption_button(
        symbol,
        Tooltip::new(label).shortcut(shortcut()),
        act(Project::toggle_screens),
    )
}

fn header(runner: &Runner, exhibit: Exhibit, resize: Element) -> Option<Element> {
    let (symbol, title) = match exhibit {
        Exhibit::Computer => (MaterialSymbol::COMPUTER, tr!("ade.machine.screen")),
        Exhibit::Browser => (MaterialSymbol::PUBLIC, tr!("ade.browser.title")),
        Exhibit::App(id) => (
            MaterialSymbol::WIDGETS,
            Label::from(runner.app(id)?.title.clone()),
        ),
    };
    let closing = match exhibit {
        Exhibit::Computer => tr!("ade.machine.close"),
        Exhibit::Browser | Exhibit::App(_) => tr!("ade.screens.close", app = &title.to_string()),
    };
    Some(
        row! {
            icon(symbol).extent(Length::px(GLYPH)).color(palette().text_muted);
            text(title).label().no_wrap().grow(1.0).min_width(0.0);
            outside(runner, exhibit);
            resize;
            tool(MaterialSymbol::CLOSE, closing, move |project| project.close_exhibit(exhibit));
        }
        .gap(Space::TIGHT)
        .align_items(Align::Center)
        .padding(Inset::edges(0.0, 6.0, 0.0, 12.0))
        .height(HEADER)
        .shrink(0.0)
        .fill_width()
        .any(),
    )
}

fn outside(runner: &Runner, exhibit: Exhibit) -> Option<Element> {
    let label = match exhibit {
        Exhibit::Computer => return None,
        Exhibit::Browser => tr!("ade.browser.outside"),
        Exhibit::App(id) if runner.app(id)?.opens_elsewhere => tr!("ade.screens.elsewhere"),
        Exhibit::App(_) => tr!("ade.screens.outside"),
    };
    Some(tool(MaterialSymbol::OPEN_IN_NEW, label, move |project| {
        project.open_outside(exhibit);
    }))
}

fn held_back(screens: &Screens, runner: &Runner, exhibit: Exhibit) -> Option<Element> {
    let (id, reason) = screens.held_back.as_ref()?;
    if exhibit != Exhibit::App(*id) {
        return None;
    }
    let (message, color) = match reason {
        HeldBack::Unsaved => (
            tr!("ade.screens.unsaved", app = &runner.app(*id)?.title),
            palette().accent,
        ),
        HeldBack::Empty => (
            tr!("ade.screens.empty", app = &runner.app(*id)?.title),
            palette().accent,
        ),
        HeldBack::Failed(reason) => (Label::from(reason.clone()), palette().danger),
    };
    Some(
        motion::unfold(
            (HELD_BACK, reason),
            container(notice(MaterialSymbol::INFO, message, color))
                .padding(Inset::edges(0.0, 8.0, 8.0, 8.0))
                .fill_width(),
        )
        .shrink(0.0),
    )
}

fn body(runner: &Runner, exhibit: Exhibit) -> Element {
    match exhibit {
        Exhibit::Computer => machine::view(runner.machine()),
        Exhibit::Browser => runner.browser().map_or_else(Element::empty, |browser| {
            browsing::view(runner.browsing(), browser.turns())
        }),
        Exhibit::App(id) => match runner.app(id) {
            Some(app) if app.embed.windows().is_empty() => frame(opening(app)).any(),
            Some(app) => frame(embed_view(&app.embed).fill()).any(),
            None => Element::empty(),
        },
    }
}

fn opening(app: &OpenedApp) -> Element {
    container(
        column! {
            spinner().extent(Length::px(SPINNER));
            text(tr!("ade.screens.opening", app = &app.title)).caption().muted();
        }
        .gap(Space::SNUG)
        .align_items(Align::Center),
    )
    .center()
    .fill()
    .any()
    .keyed(OPENING)
    .transition(fade())
}

pub(crate) fn tool(
    symbol: MaterialSymbol,
    label: Label,
    press: impl Fn(&mut Project) + 'static,
) -> Element {
    tool_when(true, symbol, label, press)
}

pub(crate) fn tool_when(
    enabled: bool,
    symbol: MaterialSymbol,
    label: Label,
    press: impl Fn(&mut Project) + 'static,
) -> Element {
    button(icon(symbol).extent(Length::px(TOOL)))
        .icon_only()
        .ghost()
        .small()
        .enabled(enabled)
        .on_press(act(press))
        .tooltip(label)
}

impl Project {
    pub(super) fn toggle_screens(&mut self) {
        if !is_present(self) {
            return skip_view();
        }
        motion::reshape();
        let extent = match self.screens().is_hidden() {
            true => Extent::Beside,
            false => Extent::Hidden,
        };
        self.screens_mut().arrange(extent);
    }

    fn close_exhibit(&mut self, exhibit: Exhibit) {
        self.with_open_runner(|runner| match exhibit {
            Exhibit::Computer => runner.close_machine(),
            Exhibit::Browser => runner.close_browser(),
            Exhibit::App(id) => runner.close_app(id),
        });
    }

    fn open_outside(&mut self, exhibit: Exhibit) {
        let Some(stage) = self.runner().and_then(Runner::stage).cloned() else {
            return;
        };
        match exhibit {
            Exhibit::Computer => {}
            Exhibit::Browser => open_page(&stage),
            Exhibit::App(id) => {
                self.screens_mut().held_back = None;
                let thread = self.open_thread().to_owned();
                spawn(
                    async move {
                        let token = tokio::task::spawn_blocking(rikka_app::activation_token);
                        let token = token.await.ok().flatten();
                        stage.apps().open_outside(id, token).await
                    },
                    given(move |project, opened: Result<Handover, String>| {
                        project.opened_outside(&thread, id, opened);
                    }),
                );
            }
        }
    }

    fn opened_outside(&mut self, thread: &str, id: u64, opened: Result<Handover, String>) {
        if self.open_thread() != thread {
            return skip_view();
        }
        let reason = match opened {
            Ok(Handover::Opened) => return skip_view(),
            Ok(Handover::Empty) => HeldBack::Empty,
            Ok(Handover::Unsaved) => HeldBack::Unsaved,
            Err(reason) => HeldBack::Failed(reason),
        };
        self.screens_mut().held_back = Some((id, reason));
    }

    pub(super) fn staged(&mut self, thread: &str) {
        self.exhibit(thread, Runner::staged);
    }

    pub(super) fn browsed(&mut self, thread: &str) {
        self.exhibit(thread, Runner::browsed);
    }

    pub(super) fn machine_stands(&mut self, thread: &str, standing: Status) {
        self.exhibit(thread, |runner| runner.machine_stands(standing));
    }

    fn exhibit(&mut self, thread: &str, follow: impl FnOnce(&mut Runner)) {
        let mut lineup = None;
        self.with_runner(thread, |runner| {
            follow(runner);
            lineup = runner.line_up();
        });
        if let Some(lineup) = lineup
            && self.open_thread() == thread
        {
            motion::reshape();
            self.screens_mut().follow(&lineup);
        }
    }
}

fn open_page(stage: &Stage) {
    let tabs = stage.browser().map(Browser::tabs).unwrap_or_default();
    if let Some(page) = tabs.into_iter().find(|tab| tab.active) {
        open_outside(page.uri);
    }
}

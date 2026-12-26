use rikka_app::prelude::*;
use rikka_format::format_bytes;
use rikka_nt_home::StartupItem;
use rikka_nt_launch::{Category, Component, Host, Invocation, Ntsync, Priorities, Purpose, Tool};
use rikka_widgets::{column, row};

use super::component::WindowsApps;
use super::reading::Reading;
use super::view::{line, symbol};
use crate::info_row::info_row;
use crate::notice::notice;

pub(super) fn view(page: &WindowsApps, reading: &Reading) -> Element {
    let components = Category::ALL.into_iter().flat_map(|category| {
        let all = Component::all().iter();
        all.filter(move |component| component.category == category)
    });
    let components: Vec<Element> = components
        .map(|known| component(page, reading, known))
        .collect();
    let chosen = &reading.installation.config.startup;
    let startup: Vec<Element> = reading
        .startup
        .iter()
        .map(|item| startup_item(item, chosen.contains(&item.name)))
        .collect();
    column! {
        for problem in problems(&reading.host) {
            notice(MaterialSymbol::WARNING, palette().warning, problem);
        }
        section(
            tr!("settings.windows-apps.advanced.components"),
            column! {
                for component in components {
                    component;
                }
            }
            .gap(Space::NORMAL)
            .fill_width(),
        );
        if !startup.is_empty() {
            section(
                tr!("settings.windows-apps.advanced.startup"),
                column! {
                    for item in startup {
                        item;
                    }
                }
                .gap(Space::NORMAL)
                .fill_width(),
            );
        }
        section(tr!("settings.windows-apps.advanced.tools"), tools());
        section(tr!("settings.windows-apps.advanced.about"), about(page, reading));
    }
    .gap(Space::ROOMY)
    .fill_width()
    .any()
}

fn problems(host: &Host) -> Vec<Label> {
    let ntsync = match host.ntsync {
        Ntsync::Available => None,
        Ntsync::NotLoaded => Some(tr!("settings.windows-apps.problem.ntsync-unloaded")),
        Ntsync::KernelTooOld => Some(tr!(
            "settings.windows-apps.problem.ntsync-kernel",
            kernel = host.kernel.as_str()
        )),
    };
    let priorities = match host.priorities {
        Priorities::Full => None,
        Priorities::Limited => Some(tr!("settings.windows-apps.problem.priorities")),
    };
    let graphics = host.cards.is_empty();
    let graphics = graphics.then(|| tr!("settings.windows-apps.problem.graphics"));
    [ntsync, graphics, priorities]
        .into_iter()
        .flatten()
        .collect()
}

fn component(page: &WindowsApps, reading: &Reading, known: &'static Component) -> Element {
    let (picture, purpose) = match known.category {
        Category::VisualCpp => (
            MaterialSymbol::CODE,
            tr!("settings.windows-apps.advanced.for-visual-cpp"),
        ),
        Category::DotNet => (
            MaterialSymbol::DATA_OBJECT,
            tr!("settings.windows-apps.advanced.for-dotnet"),
        ),
        Category::Games => (
            MaterialSymbol::SPORTS_ESPORTS,
            tr!("settings.windows-apps.advanced.for-games"),
        ),
    };
    let mut runs = reading.runs.iter();
    let is_busy = runs.any(|run| matches!(run.purpose, Purpose::Component(_)));
    let action = if page.is_running(&Purpose::Component(known.id.to_owned())) {
        motion::swap("installing", spinner().extent(Length::px(18.0)))
    } else if reading.components.contains(known.id) {
        motion::swap(
            "installed",
            badge(tr!("settings.windows-apps.advanced.installed"))
                .symbol(MaterialSymbol::CHECK)
                .tint(palette().success),
        )
    } else {
        motion::swap(
            "missing",
            button(tr!("settings.windows-apps.advanced.install"))
                .secondary()
                .small()
                .enabled(!is_busy)
                .on_press(move |page: &mut WindowsApps| {
                    page.launch(&Invocation::Component(known));
                }),
        )
    };
    line(symbol(picture), known.name, purpose, action)
}

fn startup_item(item: &StartupItem, is_on: bool) -> Element {
    let name = item.name.clone();
    line(
        symbol(MaterialSymbol::ROCKET_LAUNCH),
        item.name.clone(),
        item.command.clone(),
        switch(is_on).on_toggle(move |page: &mut WindowsApps, is_on: bool| {
            page.set_startup(name.clone(), is_on);
        }),
    )
    .keyed(("settings-windows-startup", item.name.clone()))
}

fn tools() -> impl View {
    let name = |tool: Tool| match tool {
        Tool::CommandPrompt => tr!("settings.windows-apps.tool.command-prompt"),
        Tool::PowerShell => tr!("settings.windows-apps.tool.powershell"),
        Tool::RegistryEditor => tr!("settings.windows-apps.tool.registry-editor"),
        Tool::TaskManager => tr!("settings.windows-apps.tool.task-manager"),
        Tool::ControlPanel => tr!("settings.windows-apps.tool.control-panel"),
        Tool::Notepad => tr!("settings.windows-apps.tool.notepad"),
        Tool::SystemInformation => tr!("settings.windows-apps.tool.system-information"),
    };
    row_of(Tool::ALL.map(|tool| {
        button(name(tool))
            .secondary()
            .small()
            .on_press(move |page: &mut WindowsApps| page.launch(&Invocation::Tool(tool)))
            .any()
    }))
    .wrap_items()
    .gap(Space::SNUG)
    .fill_width()
}

fn about(page: &WindowsApps, reading: &Reading) -> impl View {
    let base = reading.installation.base.as_ref();
    let version = base.map(|base| {
        let known = &base.manifest;
        format!("{} {}.{}", known.name, known.build, known.revision)
    });
    let size = base.map(|base| format_bytes(base.manifest.bytes));
    let programs = reading.processes.iter();
    let running = programs.filter(|process| !process.is_of_system).count();
    let detailed = reading.installation.config.settings.detailed_log;
    let confirm = page.asks_to_reset().then(|| {
        row! {
            text(tr!("settings.windows-apps.advanced.reset-body"))
                .label()
                .grow(1.0)
                .min_width(0.0);
            button(tr!("settings.windows-apps.advanced.reset-accept"))
                .danger()
                .on_press(WindowsApps::reset);
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center)
        .fill_width()
    });
    column! {
        info_row(
            tr!("settings.windows-apps.advanced.version"),
            version.unwrap_or_default(),
        );
        info_row(tr!("settings.windows-apps.advanced.size"), size.unwrap_or_default());
        field(
            tr!("settings.windows-apps.advanced.running", count = running as i64),
            button(tr!("settings.windows-apps.advanced.stop"))
                .secondary()
                .small()
                .enabled(!reading.processes.is_empty())
                .on_press(WindowsApps::stop),
        );
        field(
            tr!("settings.windows-apps.advanced.detailed-log"),
            switch(detailed).on_toggle(|page: &mut WindowsApps, is_on: bool| {
                page.set(move |settings| settings.detailed_log = is_on);
            }),
        );
        row! {
            button(labelled(
                MaterialSymbol::FOLDER_OPEN,
                tr!("settings.windows-apps.advanced.drive"),
            ))
            .secondary()
            .small()
            .on_press(WindowsApps::open_drive);
            button(labelled(
                MaterialSymbol::RECEIPT_LONG,
                tr!("settings.windows-apps.advanced.logs"),
            ))
            .secondary()
            .small()
            .on_press(WindowsApps::open_logs);
            spacer().grow(1.0);
            button(tr!("settings.windows-apps.advanced.reset"))
                .secondary()
                .small()
                .on_press(WindowsApps::ask_to_reset);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width();
        collapsible(confirm).fill_width();
    }
    .gap(Space::NORMAL)
    .fill_width()
}

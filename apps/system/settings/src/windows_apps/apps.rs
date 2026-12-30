use std::sync::Arc;

use rikka_app::prelude::*;
use rikka_format::format_bytes;
use rikka_nt_home::{Program, ProgramOrigin, Software};
use rikka_nt_launch::{Invocation, Purpose};
use rikka_widgets::{column, row};

use super::component::WindowsApps;
use super::options;
use super::reading::Reading;
use super::view::{line, symbol};

const ICON: f32 = 32.0;

pub(super) fn view(page: &WindowsApps, reading: &Reading) -> Element {
    let programs = reading.installation.config.programs.iter();
    let programs: Vec<Element> = programs
        .map(|known| program(page, reading, known))
        .collect();
    let software: Vec<Element> = reading.software.iter().map(software).collect();
    column! {
        section(
            tr!("settings.windows-apps.apps.title"),
            column! {
                if programs.is_empty() {
                    text(tr!("settings.windows-apps.apps.empty")).label().muted();
                }
                for program in programs {
                    program;
                }
                row! {
                    spacer().grow(1.0);
                    button(labelled(
                        MaterialSymbol::ADD,
                        tr!("settings.windows-apps.apps.add"),
                    ))
                    .secondary()
                    .small()
                    .on_press(WindowsApps::choose_program);
                }
                .fill_width();
            }
            .gap(Space::NORMAL)
            .fill_width(),
        );
        if !software.is_empty() {
            section(
                tr!("settings.windows-apps.software.title"),
                column! {
                    for known in software {
                        known;
                    }
                }
                .gap(Space::NORMAL)
                .fill_width(),
            );
        }
    }
    .gap(Space::ROOMY)
    .fill_width()
    .any()
}

fn picture(reading: &Reading, program: &Program) -> Element {
    let size = Length::px(ICON);
    if reading.pictured.contains(&program.id) {
        let path = reading.installation.icon(&program.id);
        image(ImageSource::file(Arc::from(path.as_path())))
            .fit(ImageFit::Contain)
            .size(size, size)
            .any()
    } else {
        container(symbol(MaterialSymbol::APPS))
            .center()
            .size(size, size)
            .any()
    }
}

fn program(page: &WindowsApps, reading: &Reading, program: &Program) -> Element {
    let is_running = page.is_running(&Purpose::Program(program.id.clone()));
    let played = Invocation::Program {
        id: program.id.clone(),
        arguments: Vec::new(),
    };
    let unfolded = program.id.clone();
    let is_unfolded = page.is_unfolded(&program.id);
    let symbol_of_settings = if is_unfolded {
        MaterialSymbol::EXPAND_LESS
    } else {
        MaterialSymbol::TUNE
    };
    let actions = row! {
        if is_running {
            motion::swap("running", spinner().extent(Length::px(18.0)));
        } else {
            motion::swap(
                "idle",
                button(tr!("settings.windows-apps.apps.open"))
                    .secondary()
                    .small()
                    .on_press(move |page: &mut WindowsApps| page.launch(&played)),
            );
        }
        button(icon(symbol_of_settings))
            .ghost()
            .small()
            .icon_only()
            .on_press(move |page: &mut WindowsApps| page.unfold(unfolded.clone()))
            .tooltip(tr!("settings.windows-apps.apps.settings"));
    }
    .gap(Space::TIGHT)
    .align_items(Align::Center);
    let details = is_unfolded.then(|| {
        container(details(reading, program))
            .padding(Inset::xy(Space::NORMAL, Space::SNUG))
            .fill_width()
    });
    column! {
        line(
            picture(reading, program),
            program.name.clone(),
            program.target.as_str().to_owned(),
            actions,
        );
        collapsible(details).lead(Space::SNUG).fill_width();
    }
    .fill_width()
    .any()
    .keyed(("settings-windows-program", program.id.clone()))
}

fn details(reading: &Reading, program: &Program) -> impl View {
    let listed = program.id.clone();
    let removed = program.id.clone();
    column! {
        field(
            tr!("settings.windows-apps.apps.in-launcher"),
            switch(program.is_in_launcher).on_toggle(move |page: &mut WindowsApps, is_on: bool| {
                page.change_program(listed.clone(), move |program| program.is_in_launcher = is_on);
            }),
        );
        if program.target.executable().is_some() {
            options::of_program(reading, program);
        }
        if program.origin == ProgramOrigin::Added {
            row! {
                spacer().grow(1.0);
                button(tr!("settings.windows-apps.apps.remove"))
                    .secondary()
                    .small()
                    .on_press(move |page: &mut WindowsApps| page.remove_program(removed.clone()));
            }
            .fill_width();
        }
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn software(known: &Software) -> Element {
    let size = known.size.map(format_bytes);
    let details = [known.version.clone(), known.publisher.clone(), size];
    let details: Vec<String> = details.into_iter().flatten().collect();
    let uninstall = Invocation::Command(known.uninstaller.clone());
    line(
        symbol(MaterialSymbol::DEPLOYED_CODE),
        known.name.clone(),
        details.join(" · "),
        button(tr!("settings.windows-apps.software.uninstall"))
            .secondary()
            .small()
            .on_press(move |page: &mut WindowsApps| page.launch(&uninstall)),
    )
    .keyed(("settings-windows-software", known.id.clone()))
}

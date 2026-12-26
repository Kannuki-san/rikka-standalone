use rikka_app::prelude::*;
use rikka_nt_home::{Language, OlderWindows, Program, ProgramSettings, Settings};
use rikka_nt_launch::{Card, GpuVendor, Host};
use rikka_widgets::{column, row};

use super::component::{Form, WindowsApps};
use super::reading::Reading;
use crate::notice::notice;
use crate::picker::default_picker;

const SCALES: [u32; 7] = [100, 125, 150, 175, 200, 250, 300];
const FRAME_LIMITS: [u32; 9] = [30, 40, 60, 72, 90, 120, 144, 165, 240];

fn language_name(language: Language) -> Label {
    Label::from(language.name())
}

fn windows_name(windows: OlderWindows) -> Label {
    Label::from(match windows {
        OlderWindows::Eight => "Windows 8",
        OlderWindows::Seven => "Windows 7",
        OlderWindows::Vista => "Windows Vista",
        OlderWindows::Xp => "Windows XP",
    })
}

pub(super) fn card_name(card: &Card) -> String {
    let maker = match card.vendor {
        GpuVendor::Amd => "AMD".to_owned(),
        GpuVendor::Intel => "Intel".to_owned(),
        GpuVendor::Nvidia => "NVIDIA".to_owned(),
        GpuVendor::Other(code) => format!("{code:04x}"),
    };
    format!("{maker} {:04x} ({})", card.device, card.slot)
}

fn position<T: PartialEq>(all: &[T], chosen: Option<&T>) -> Option<usize> {
    chosen.and_then(|chosen| all.iter().position(|known| known == chosen))
}

fn toggle(label: Label, is_on: bool, set: fn(&mut Settings, bool)) -> Field {
    field(
        label,
        switch(is_on).on_toggle(move |page: &mut WindowsApps, is_on: bool| {
            page.set(move |settings| set(settings, is_on));
        }),
    )
}

pub(super) fn view(page: &WindowsApps, reading: &Reading) -> Element {
    let settings = &reading.installation.config.settings;
    column! {
        if !reading.processes.is_empty() {
            notice(
                MaterialSymbol::INFO,
                palette().accent,
                tr!("settings.windows-apps.options.next-start"),
            );
        }
        section(tr!("settings.windows-apps.options.display"), display(settings));
        section(
            tr!("settings.windows-apps.options.graphics"),
            graphics(&reading.host, settings),
        );
        section(
            tr!("settings.windows-apps.options.variables"),
            variables(page.form(), settings),
        );
    }
    .gap(Space::ROOMY)
    .fill_width()
    .any()
}

fn display(settings: &Settings) -> impl View {
    column! {
        field(
            tr!("settings.windows-apps.options.scale"),
            default_picker(
                tr!("settings.windows-apps.options.scale-display"),
                SCALES.map(|scale| Label::from(format!("{scale}%"))),
                position(&SCALES, settings.scale.as_ref()),
                |page: &mut WindowsApps, at: Option<usize>| {
                    let scale = at.and_then(|at| SCALES.get(at).copied());
                    page.set(move |settings| settings.scale = scale);
                },
            ),
        );
        field(
            tr!("settings.windows-apps.options.language"),
            default_picker(
                tr!("settings.windows-apps.options.language-installed"),
                Language::ALL.iter().copied().map(language_name),
                position(Language::ALL, settings.language.as_ref()),
                |page: &mut WindowsApps, at: Option<usize>| {
                    let language = at.and_then(|at| Language::ALL.get(at).copied());
                    page.set(move |settings| settings.language = language);
                },
            ),
        );
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn graphics(host: &Host, settings: &Settings) -> impl View {
    let slots: Vec<String> = host.cards.iter().map(|card| card.slot.clone()).collect();
    let names: Vec<Label> = host
        .cards
        .iter()
        .map(|card| card_name(card).into())
        .collect();
    let card = position(&slots, settings.gpu.as_ref());
    let has_nvidia = host.has_gpu(GpuVendor::Nvidia);
    column! {
        if slots.len() > 1 {
            field(
                tr!("settings.windows-apps.options.gpu"),
                default_picker(
                    tr!("settings.windows-apps.options.gpu-strongest"),
                    names,
                    card,
                    move |page: &mut WindowsApps, at: Option<usize>| {
                        let gpu = at.and_then(|at| slots.get(at).cloned());
                        page.set(move |settings| settings.gpu = gpu);
                    },
                ),
            );
        }
        field(
            tr!("settings.windows-apps.options.frame-limit"),
            default_picker(
                tr!("settings.windows-apps.options.frame-limit-none"),
                FRAME_LIMITS.map(|limit| Label::from(format!("{limit} fps"))),
                position(&FRAME_LIMITS, settings.frame_limit.as_ref()),
                |page: &mut WindowsApps, at: Option<usize>| {
                    let limit = at.and_then(|at| FRAME_LIMITS.get(at).copied());
                    page.set(move |settings| settings.frame_limit = limit);
                },
            ),
        );
        toggle(
            tr!("settings.windows-apps.options.frame-rate"),
            settings.shows_frame_rate,
            |settings, is_on| settings.shows_frame_rate = is_on,
        );
        toggle(tr!("settings.windows-apps.options.hdr"), settings.hdr, |settings, is_on| {
            settings.hdr = is_on;
        });
        if has_nvidia {
            toggle(
                tr!("settings.windows-apps.options.dlss"),
                settings.dlss,
                |settings, is_on| settings.dlss = is_on,
            );
            toggle(
                tr!("settings.windows-apps.options.reflex"),
                settings.reflex,
                |settings, is_on| settings.reflex = is_on,
            );
        }
        toggle(
            tr!("settings.windows-apps.options.performance"),
            settings.performance_mode,
            |settings, is_on| settings.performance_mode = is_on,
        );
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn variables(form: &Form, settings: &Settings) -> impl View {
    column! {
        for variable in &settings.variables {
            row! {
                text(format!("{}={}", variable.name, variable.value))
                    .label()
                    .grow(1.0)
                    .min_width(0.0);
                button(icon(MaterialSymbol::CLOSE))
                    .ghost()
                    .small()
                    .icon_only()
                    .on_press({
                        let name = variable.name.clone();
                        move |page: &mut WindowsApps| {
                            let name = name.clone();
                            page.set(move |settings| {
                                settings.variables.retain(|known| known.name != name);
                            });
                        }
                    })
                    .tooltip(tr!("settings.windows-apps.options.variable-remove"));
            }
            .gap(Space::SNUG)
            .align_items(Align::Center)
            .fill_width()
            .any()
            .keyed(("settings-windows-variable", variable.name.clone()));
        }
        row! {
            text_field(&form.name)
                .placeholder(tr!("settings.windows-apps.options.variable-name"))
                .on_change(|| {})
                .on_submit(WindowsApps::add_variable)
                .grow(1.0);
            text_field(&form.value)
                .placeholder(tr!("settings.windows-apps.options.variable-value"))
                .on_change(|| {})
                .on_submit(WindowsApps::add_variable)
                .grow(1.0);
            button(tr!("settings.windows-apps.options.variable-add"))
                .secondary()
                .on_press(WindowsApps::add_variable);
        }
        .gap(Space::SNUG)
        .align_items(Align::Center)
        .fill_width();
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn as_for_all() -> Label {
    tr!("settings.windows-apps.options.as-for-all")
}

fn of_its_own(
    program: &Program,
    label: Label,
    chosen: Option<bool>,
    set: fn(&mut ProgramSettings, Option<bool>),
) -> Field {
    const STATES: [bool; 2] = [true, false];
    let id = program.id.clone();
    field(
        label,
        default_picker(
            as_for_all(),
            [
                tr!("settings.windows-apps.options.on"),
                tr!("settings.windows-apps.options.off"),
            ],
            position(&STATES, chosen.as_ref()),
            move |page: &mut WindowsApps, at: Option<usize>| {
                let chosen = at.and_then(|at| STATES.get(at).copied());
                page.set_program(id.clone(), move |settings| set(settings, chosen));
            },
        ),
    )
}

pub(super) fn of_program(reading: &Reading, program: &Program) -> impl View {
    let own = &program.settings;
    let host = &reading.host;
    let slots: Vec<String> = host.cards.iter().map(|card| card.slot.clone()).collect();
    let names: Vec<Label> = host
        .cards
        .iter()
        .map(|card| card_name(card).into())
        .collect();
    let card = position(&slots, own.gpu.as_ref());
    let limits: Vec<u32> = [0].into_iter().chain(FRAME_LIMITS).collect();
    let limit = position(&limits, own.frame_limit.as_ref());
    let limit_names = limits.iter().map(|limit| match limit {
        0 => tr!("settings.windows-apps.options.frame-limit-none"),
        limit => Label::from(format!("{limit} fps")),
    });
    let limit_names: Vec<Label> = limit_names.collect();
    let id = || program.id.clone();
    let (older, language, gpu, frames) = (id(), id(), id(), id());
    column! {
        field(
            tr!("settings.windows-apps.options.compatibility"),
            default_picker(
                Label::from("Windows 11"),
                OlderWindows::ALL.map(windows_name),
                position(&OlderWindows::ALL, own.compatibility.as_ref()),
                move |page: &mut WindowsApps, at: Option<usize>| {
                    let chosen = at.and_then(|at| OlderWindows::ALL.get(at).copied());
                    page.set_program(older.clone(), move |own| own.compatibility = chosen);
                },
            ),
        );
        field(
            tr!("settings.windows-apps.options.language"),
            default_picker(
                as_for_all(),
                Language::ALL.iter().copied().map(language_name),
                position(Language::ALL, own.language.as_ref()),
                move |page: &mut WindowsApps, at: Option<usize>| {
                    let chosen = at.and_then(|at| Language::ALL.get(at).copied());
                    page.set_program(language.clone(), move |own| own.language = chosen);
                },
            ),
        );
        if slots.len() > 1 {
            field(
                tr!("settings.windows-apps.options.gpu"),
                default_picker(
                    as_for_all(),
                    names,
                    card,
                    move |page: &mut WindowsApps, at: Option<usize>| {
                        let chosen = at.and_then(|at| slots.get(at).cloned());
                        page.set_program(gpu.clone(), move |own| own.gpu = chosen);
                    },
                ),
            );
        }
        field(
            tr!("settings.windows-apps.options.frame-limit"),
            default_picker(
                as_for_all(),
                limit_names,
                limit,
                move |page: &mut WindowsApps, at: Option<usize>| {
                    let chosen = at.and_then(|at| limits.get(at).copied());
                    page.set_program(frames.clone(), move |own| own.frame_limit = chosen);
                },
            ),
        );
        of_its_own(
            program,
            tr!("settings.windows-apps.options.frame-rate"),
            own.shows_frame_rate,
            |own, chosen| own.shows_frame_rate = chosen,
        );
        of_its_own(program, tr!("settings.windows-apps.options.hdr"), own.hdr, |own, chosen| {
            own.hdr = chosen;
        });
        if host.has_gpu(GpuVendor::Nvidia) {
            of_its_own(
                program,
                tr!("settings.windows-apps.options.reflex"),
                own.reflex,
                |own, chosen| own.reflex = chosen,
            );
        }
    }
    .gap(Space::NORMAL)
    .fill_width()
}

use std::sync::Arc;

use rikka_android_session::App;
use rikka_app::prelude::*;
use rikka_widgets::{column, row};

use super::component::{AndroidApps, Reading, Unfolded};
use super::google::google;
use crate::notice::{acting_notice, notice};

const ICON: f32 = 32.0;

pub(crate) fn view(page: &AndroidApps) -> impl View {
    column! {
        page.failure().map(|reason| {
            notice(
                MaterialSymbol::ERROR,
                palette().danger,
                tr!("settings.android-apps.failed", reason = reason),
            )
        });
        match page.reading() {
            None => motion::swap("settings-android-apps-loading", waiting()),
            Some(reading) if !reading.is_installed => motion::swap(
                "settings-android-apps-absent",
                column! {
                    acting_notice(
                        MaterialSymbol::DOWNLOAD,
                        palette().accent,
                        tr!("settings.android-apps.absent"),
                        tr!("settings.android-apps.prepare"),
                        AndroidApps::prepare,
                    );
                    google(page, reading);
                }
                .gap(Space::ROOMY)
                .fill_width(),
            ),
            Some(reading) => motion::swap(
                "settings-android-apps-present",
                column! {
                    apps(page, reading);
                    google(page, reading);
                    options(reading);
                }
                .gap(Space::ROOMY)
                .fill_width(),
            ),
        }
    }
    .gap(Space::ROOMY)
    .fill_width()
}

fn waiting() -> impl View {
    row! {
        spinner();
        text(tr!("settings.android-apps.reading")).label().muted();
    }
    .gap(Space::SNUG)
    .align_items(Align::Center)
}

fn apps(page: &AndroidApps, reading: &Reading) -> impl View {
    let known: Vec<Element> = reading
        .apps
        .iter()
        .filter(|app| app.google.is_none())
        .map(|app| entry(app, page.unfolded(&app.package)))
        .collect();
    section(
        tr!("settings.android-apps.apps.title"),
        column! {
            if known.is_empty() {
                text(tr!("settings.android-apps.apps.empty")).label().muted();
            }
            for app in known {
                app;
            }
            row! {
                spacer().grow(1.0);
                button(labelled(
                    MaterialSymbol::ADD,
                    tr!("settings.android-apps.apps.add"),
                ))
                .secondary()
                .small()
                .on_press(AndroidApps::choose_app);
            }
            .fill_width();
        }
        .gap(Space::NORMAL)
        .fill_width(),
    )
}

fn picture(app: &App) -> Element {
    let size = Length::px(ICON);
    match &app.icon {
        Some(file) => image(ImageSource::file(Arc::from(file.as_path())))
            .fit(ImageFit::Contain)
            .size(size, size)
            .any(),
        None => container(
            icon(MaterialSymbol::ANDROID)
                .extent(Length::px(20.0))
                .color(palette().text_muted),
        )
        .center()
        .size(size, size)
        .any(),
    }
}

fn entry(app: &App, unfolded: Option<&Unfolded>) -> Element {
    let (opened, shown) = (app.package.clone(), app.package.clone());
    let symbol = match unfolded {
        Some(_) => MaterialSymbol::EXPAND_LESS,
        None => MaterialSymbol::TUNE,
    };
    let details = unfolded.map(|unfolded| {
        container(details(app, unfolded))
            .padding(Inset::xy(Space::NORMAL, Space::SNUG))
            .fill_width()
    });
    column! {
        row! {
            picture(app);
            column! {
                text(app.label.clone()).label().semibold().no_wrap().fill_width();
                text(app.version.clone().unwrap_or_default())
                    .caption()
                    .muted()
                    .no_wrap()
                    .fill_width();
            }
            .gap(Space::HAIR)
            .grow(1.0)
            .min_width(0.0);
            button(tr!("settings.android-apps.apps.open"))
                .secondary()
                .small()
                .on_press(move |page: &mut AndroidApps| page.open(opened.clone()));
            button(icon(symbol))
                .ghost()
                .small()
                .icon_only()
                .on_press(move |page: &mut AndroidApps| page.unfold(shown.clone()))
                .tooltip(tr!("settings.android-apps.apps.settings"));
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center)
        .fill_width();
        collapsible(details).lead(Space::SNUG).fill_width();
    }
    .fill_width()
    .any()
    .keyed(("settings-android-app", app.package.clone()))
}

fn details(app: &App, unfolded: &Unfolded) -> impl View {
    let removed = app.package.clone();
    let permissions: Vec<Element> = unfolded
        .permissions
        .iter()
        .flatten()
        .map(|permission| {
            let (package, name) = (app.package.clone(), permission.name.clone());
            field(
                permission.label.clone(),
                switch(permission.is_granted).on_toggle(
                    move |page: &mut AndroidApps, is_on: bool| {
                        page.grant(package.clone(), name.clone(), is_on);
                    },
                ),
            )
            .any()
            .keyed(("settings-android-permission", permission.name.clone()))
        })
        .collect();
    column! {
        if unfolded.permissions.is_none() {
            motion::swap("reading", waiting());
        } else if permissions.is_empty() {
            motion::swap(
                "none",
                text(tr!("settings.android-apps.apps.no-permissions")).label().muted(),
            );
        }
        for permission in permissions {
            permission;
        }
        row! {
            text(app.package.clone()).caption().muted().no_wrap().grow(1.0).min_width(0.0);
            button(tr!("settings.android-apps.apps.uninstall"))
                .secondary()
                .small()
                .on_press(move |page: &mut AndroidApps| page.uninstall(removed.clone()));
        }
        .gap(Space::NORMAL)
        .align_items(Align::Center)
        .fill_width();
    }
    .gap(Space::NORMAL)
    .fill_width()
}

fn options(reading: &Reading) -> impl View {
    section(
        tr!("settings.android-apps.options.title"),
        column! {
            field(
                tr!("settings.android-apps.options.start"),
                switch(reading.config.starts_with_desktop)
                    .on_toggle(|page: &mut AndroidApps, is_on: bool| page.start_with_desktop(is_on)),
            );
            row! {
                spacer().grow(1.0);
                button(tr!("settings.android-apps.options.stop"))
                    .secondary()
                    .small()
                    .on_press(AndroidApps::stop);
            }
            .fill_width();
        }
        .gap(Space::NORMAL)
        .fill_width(),
    )
}

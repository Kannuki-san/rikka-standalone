use rikka_app::prelude::*;
use rikka_widgets::row;

use crate::menus::{self, Menus};
use crate::shell::Shell;

const STAGE: &str = "browser-stage";
const LEAVING: &str = "browser-leaving";
const DELETING: &str = "browser-deleting";

pub(crate) fn view(shell: &Shell) -> Element {
    let stage = component(|shell: &Shell| shell, stage)
        .fill()
        .build()
        .keyed(STAGE);
    let leaving = shell.leaving.map(|_| leaving(shell)).unwrap_or_default();
    let deleting = shell
        .deleting
        .and_then(|deleting| deleting.prompt(shell))
        .map(|prompt| prompt.keyed(DELETING).centered_on(STAGE).with_scrim())
        .unwrap_or_default();
    column_of(std::iter::once(stage).chain(leaving).chain(deleting))
        .fill()
        .build()
}

fn leaving(shell: &Shell) -> Vec<Element> {
    confirm_prompt(
        tr!("browser.downloads.leaving"),
        tr!(
            "browser.downloads.leaving-detail",
            count = shell.running_downloads()
        ),
        tr!("browser.downloads.leave"),
        Shell::answer_leaving,
    )
    .keyed(LEAVING)
    .centered_on(STAGE)
    .with_scrim()
}

fn stage(shell: &Shell) -> Element {
    if shell.little() {
        return crate::little::view(shell);
    }
    let body = row! {
        component(|shell: &Shell| shell, crate::overlays::sidebar);
        component(|shell: &Shell| shell, crate::corners::page)
            .grow(1.0)
            .fill_height();
    }
    .fill();
    let layers = column_of([
        body.any(),
        component(|shell: &Shell| shell, crate::sidebar::naming),
        component(|shell: &Shell| shell, menus::view),
        component(|shell: &Shell| shell, crate::overlays::view),
        column_of([component(
            |bar: &crate::command_bar::CommandBar| bar,
            crate::command_bar::view,
        )])
        .fill_width()
        .position(0.0, 0.0)
        .any(),
    ])
    .fill();
    context_request(layers, |menus: &mut Menus, at: Point| menus.open_at(at))
        .fill()
        .build()
}

use files_core::ViewMode;
use rikka_app::prelude::*;

use crate::browsing::items::{self, VIEW_MODES};
use crate::browsing::{Browsing, Commands, Rows};
use crate::wording;

pub(crate) fn view<B: Browsing>(owner: &B) -> ToolItem {
    let mode = owner.tab().mode();
    let (symbol, other) = match mode {
        ViewMode::Icons => (MaterialSymbol::VIEW_LIST, ViewMode::Details),
        ViewMode::Details => (MaterialSymbol::GRID_VIEW, ViewMode::Icons),
    };
    let toggle = tool_button(symbol, wording::view_mode(other))
        .control_size(ControlSize::Medium)
        .on_press(move |owner: &mut B| owner.view_as(other));
    tool_item(toggle).overflow([menu_item(tr!("files.toolbar.view"))
        .icon(MaterialSymbol::GRID_VIEW)
        .choices(
            VIEW_MODES.map(wording::view_mode),
            VIEW_MODES.iter().position(|each| *each == mode),
            |owner: &mut B, index: usize| {
                if let Some(mode) = VIEW_MODES.get(index) {
                    owner.view_as(*mode);
                }
            },
        )])
}

pub(crate) fn sort<B: Browsing>(owner: &B) -> ToolItem {
    let mut rows = Rows::default();
    items::sorting(owner, &mut rows);
    menu(MaterialSymbol::SORT, tr!("files.toolbar.sort"), rows)
}

pub(crate) fn menu(symbol: MaterialSymbol, label: Label, rows: Rows) -> ToolItem {
    let items = rows.finish();
    tool_menu(symbol, label, move || items.clone())
        .control_size(ControlSize::Medium)
        .into()
}

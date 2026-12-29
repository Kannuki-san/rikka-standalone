use ade_config::Pin;
use rikka_app::prelude::*;
use rikka_widgets::{column, row};

use crate::project::palette::WIDTH;
use crate::workbench::{self, FrameId, Workbench};

#[derive(Debug)]
pub(crate) struct Renaming {
    pin: Pin,
    title: TextDocument,
}

impl Renaming {
    pub(crate) fn new(pin: Pin, title: &str) -> Renaming {
        let title = TextDocument::new(title);
        title.select_all();
        Renaming { pin, title }
    }

    pub(crate) fn pin(&self) -> &Pin {
        &self.pin
    }
}

pub(super) fn view(renaming: &Renaming, frame: FrameId) -> Element {
    popover(
        column! {
            text(tr!("ade.rename.title")).label().medium();
            text_field(&renaming.title)
                .autofocus(true)
                .claims_focus(true)
                .on_submit(move |workbench: &mut Workbench| rename(workbench, frame))
                .on_key(move |workbench: &mut Workbench, key: Key, _: Modifiers| {
                    let cancels = key == Key::Escape;
                    if cancels {
                        workbench.close_renaming(frame);
                    }
                    cancels
                })
                .fill_width();
            row! {
                spacer().grow(1.0);
                button(text(tr!("ade.rename.cancel")))
                    .secondary()
                    .on_press(move |workbench: &mut Workbench| workbench.close_renaming(frame));
                button(text(tr!("ade.rename.accept")))
                    .primary()
                    .on_press(move |workbench: &mut Workbench| rename(workbench, frame));
            }
            .gap(Space::SNUG)
            .fill_width();
        }
        .gap(Space::NORMAL)
        .width(WIDTH),
    )
    .on_dismiss(move |workbench: &mut Workbench| workbench.close_renaming(frame))
    .any()
}

fn rename(workbench: &mut Workbench, frame: FrameId) {
    let Some(Renaming { pin, title }) = workbench.take_renaming(frame) else {
        skip_view();
        return;
    };
    if let Some(id) = workbench.live(&pin.project) {
        let title = title.text();
        workbench::within(id, move |project, _| {
            project.rename(&pin.thread, title.clone());
        });
    }
}

mod seat;
mod stage;
mod strip;
mod view;
mod watching;

use rikka_app::Sender;
use rikka_app::prelude::*;

use crate::chrome::{SIZE, SMALLEST};
use crate::video::watching::Watching;

pub(crate) fn run() -> rikka_app::Result<()> {
    App::new("rikka-ade-studio")
        .decodes_video()
        .computes()
        .i18n(rikka_i18n::embedded!())
        .windows(|_: LaunchRequest| {
            vec![
                Window::new(|sender: Sender<Watching>| Watching::new(sender), view::view)
                    .title(tr!("video.title"))
                    .size(SIZE.0, SIZE.1)
                    .min_size(SMALLEST.0, SMALLEST.1),
            ]
        })
        .run()
}

mod camera;
mod canvas;
mod checker;
mod frames;
mod seat;
mod view;
mod watching;

use rikka_app::Sender;
use rikka_app::prelude::*;

use crate::chrome::{SIZE, SMALLEST};
use crate::picture::watching::Watching;

pub(crate) fn run() -> rikka_app::Result<()> {
    App::new("rikka-ade-studio")
        .computes_in_background()
        .i18n(rikka_i18n::embedded!())
        .windows(|_: LaunchRequest| {
            vec![
                Window::new(|sender: Sender<Watching>| Watching::new(sender), view::view)
                    .title(tr!("picture.title"))
                    .size(SIZE.0, SIZE.1)
                    .min_size(SMALLEST.0, SMALLEST.1),
            ]
        })
        .run()
}

mod camera;
mod grip;
mod scene;
mod seat;
mod view;
mod watching;

use rikka_app::Sender;
use rikka_app::prelude::*;

use crate::chrome::{SIZE, SMALLEST};
use crate::model::watching::Watching;

pub(crate) fn run() -> rikka_app::Result<()> {
    App::new("rikka-ade-studio")
        .draws_3d()
        .computes_in_background()
        .i18n(rikka_i18n::embedded!())
        .windows(|_: LaunchRequest| {
            vec![
                Window::new(|sender: Sender<Watching>| Watching::new(sender), view::view)
                    .title(tr!("modeler.title"))
                    .size(SIZE.0, SIZE.1)
                    .min_size(SMALLEST.0, SMALLEST.1),
            ]
        })
        .run()
}

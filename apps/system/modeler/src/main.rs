mod assistant;
mod camera;
mod grip;
mod scene;
mod view;
mod watching;

use rikka_app::Sender;
use rikka_app::prelude::*;

use crate::watching::Watching;

const SIZE: (f32, f32) = (1120.0, 680.0);
const SMALLEST: (f32, f32) = (480.0, 270.0);

rikka_app::global_allocator!();

fn main() -> rikka_app::Result<()> {
    rikka_log::keep_beside_program();
    if rikka_assist::launched_for_tools() {
        return assistant::serve_launch();
    }
    App::new("rikka-modeler")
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

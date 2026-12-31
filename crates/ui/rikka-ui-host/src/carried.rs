//! The picture that follows the pointer during a drag.

use std::time::{Duration, Instant};

use rikka_renderer::{Renderer, Scene, Uploads};
use rikka_sync::MutexGuard;
use rikka_theme::Theme;
use rikka_types::Color;
use rikka_ui::{DragIcon, Element, Rendering, State, Ui};

use crate::resources::Resources;

const PICTURE_POLL: Duration = Duration::from_millis(16);

/// A drag icon as an interface of its own, blank once hidden.
pub struct Carried {
    ui: Ui,
    blank: Ui,
    shown: bool,
    scene: Scene,
    resources: Resources,
    uploads: Uploads,
}

impl Carried {
    #[must_use]
    pub fn new(renderer: &Renderer, icon: DragIcon, scale: f32) -> Self {
        let size = icon.size;
        let theme = icon.theme().clone();
        let mut ui = Ui::new(
            OutgoingDrag { icon },
            |carried: &OutgoingDrag| carried.icon.draw(),
            theme,
        );
        ui.set_background(Some(Color::TRANSPARENT));
        ui.set_viewport(size, scale);
        let mut blank = Ui::new((), |_: &()| Element::empty(), Theme::default());
        blank.set_background(Some(Color::TRANSPARENT));
        blank.set_viewport(size, scale);
        Self {
            ui,
            blank,
            shown: true,
            scene: Scene::new(),
            resources: Resources::new(),
            uploads: renderer.uploads(),
        }
    }

    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    pub fn hide(&mut self) {
        self.shown = false;
        self.blank.request_frame();
    }

    #[must_use]
    pub fn wants_draw(&self) -> bool {
        self.drawn().needs_render() || self.scene.has_damage()
    }

    pub fn render(&mut self) -> &mut Scene {
        let drawn = match self.shown {
            true => &mut self.ui,
            false => &mut self.blank,
        };
        drawn.render(Rendering::new(&mut self.scene).resolving(&mut self.resources));
        &mut self.scene
    }

    fn drawn(&self) -> &Ui {
        match self.shown {
            true => &self.ui,
            false => &self.blank,
        }
    }

    fn settle_pictures(&mut self) {
        if let Some(frame) = self
            .resources
            .commit_shown(std::iter::once(&self.ui), &self.uploads)
        {
            frame.deliver(&mut self.ui, &mut self.scene);
        }
    }

    fn loads_pictures(&self) -> bool {
        self.resources.wants_commit()
    }
}

impl Drop for Carried {
    fn drop(&mut self) {
        self.resources.release(&self.uploads);
    }
}

impl std::fmt::Debug for Carried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Carried")
            .field("shown", &self.shown)
            .finish_non_exhaustive()
    }
}

/// Where a window system puts a [`Carried`] on the screen.
pub trait Ghost {
    fn carried(&mut self) -> &mut Carried;

    fn wants_draw(&self) -> bool;

    fn draw(&mut self, renderer: &mut Renderer);
}

/// Draws `ghost` if it changed, and says when to look again while its pictures still load.
pub fn paint<'r>(
    ghost: &mut impl Ghost,
    renderer: impl FnOnce() -> Option<MutexGuard<'r, Renderer>>,
) -> Option<Instant> {
    ghost.carried().settle_pictures();
    if ghost.wants_draw()
        && let Some(mut renderer) = renderer()
    {
        ghost.draw(&mut renderer);
    }
    ghost
        .carried()
        .loads_pictures()
        .then(|| Instant::now() + PICTURE_POLL)
}

#[derive(State)]
struct OutgoingDrag {
    icon: DragIcon,
}

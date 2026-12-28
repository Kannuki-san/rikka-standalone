use crate::common;

use std::time::{Duration, Instant};

use crate::common::{UNCOVERED, renderer};
use rikka_renderer::Scene;
use rikka_test_renderer::TestRenderer;
use rikka_theme::{Theme, ThemeSpec, Translucency, builtin_themes};
use rikka_types::{Color, Size};
use rikka_ui::*;
use rikka_widgets::*;

const VIEW: u32 = 256;

fn pixel(pixels: &[u8], x: usize, y: usize) -> (u8, u8, u8, u8) {
    common::pixel(pixels, VIEW as usize, x, y)
}

#[derive(State)]
struct Panel {
    blue: bool,
}

fn panel_view(panel: &Panel) -> Element {
    let color = if panel.blue {
        Color::rgb(0.0, 0.0, 1.0)
    } else {
        Color::rgb(0.0, 1.0, 0.0)
    };
    container(spacer())
        .background(color)
        .width(Length::px(128.0))
        .height(Length::px(128.0))
        .margin(Inset::all(64.0))
        .build()
}

#[derive(State)]
struct Bare;

struct Haze {
    flat: bool,
}

impl Widget for Haze {
    type State = ();

    fn layout(&self) -> Layout {
        Layout::row().size(Length::px(128.0), Length::px(128.0))
    }

    fn paint(&self, _state: &mut (), ctx: &mut PaintCtx<'_>) {
        let bounds = ctx.bounds();
        let haze = Quad::new(bounds).blur(4.0);
        ctx.draw_quad(match self.flat {
            true => haze.flat(),
            false => haze,
        });
    }
}

fn haze(renderer: &mut TestRenderer, flat: bool, theme: Theme) -> Vec<u8> {
    let mut target = renderer.create_target(VIEW, VIEW).unwrap();
    let mut scene = Scene::new();
    let mut ui = TypedUi::new(Bare, move |_: &Bare| Element::new(Haze { flat }), theme);
    ui.set_background(Some(Color::rgb(0.3, 0.3, 0.3)));
    ui.set_viewport(Size::new(VIEW as f32, VIEW as f32), 1.0);
    ui.render(&mut scene);
    renderer.draw(&mut scene, &mut target).unwrap();
    renderer.read_pixels(&mut target).unwrap()
}

#[test]
fn blurred_quads_wear_the_theme_s_lens_unless_flat_and_never_its_frost() {
    let spec = &builtin_themes()[0];
    let session = Translucency::opaque().with_blur(32.0);
    let worn = |spec: ThemeSpec| Theme::from_spec(&spec).with_translucency(session);
    let mut renderer = renderer();
    let plain = haze(&mut renderer, false, Theme::from_spec(spec));

    let frosted = haze(&mut renderer, false, worn(spec.clone().frost()));
    assert!(plain == frosted, "frost lights only panes");
    let liquid = haze(&mut renderer, false, worn(spec.clone().liquid()));
    assert!(plain != liquid, "liquid themes bend a blurred quad");
    let flat = haze(&mut renderer, true, worn(spec.clone().liquid()));
    assert!(plain == flat, "a flat quad only blurs");
}

#[test]
fn unchanged_frames_draw_nothing() {
    let mut renderer = renderer();
    let mut target = renderer.create_target(VIEW, VIEW).unwrap();
    let mut scene = Scene::new();

    let mut ui = TypedUi::new(Panel { blue: true }, panel_view, Theme::dark());
    ui.set_background(Some(UNCOVERED));
    ui.set_viewport(Size::new(VIEW as f32, VIEW as f32), 1.0);
    let start = Instant::now();
    ui.render(Rendering::new(&mut scene).with_time(start));

    let out = renderer.draw(&mut scene, &mut target).unwrap();
    assert!(out.rendered());
    let px = renderer.read_pixels(&mut target).unwrap();
    assert_eq!(pixel(&px, 10, 10), (255, 0, 0, 255), "theme background");
    assert_eq!(pixel(&px, 128, 128), (0, 0, 255, 255), "panel fill");

    ui.update(|_| {});
    assert!(ui.needs_render());
    ui.render(Rendering::new(&mut scene).with_time(start));
    let out = renderer.draw(&mut scene, &mut target).unwrap();
    assert!(!out.rendered(), "no-op rebuild damaged scene");

    ui.update(|panel| panel.blue = !panel.blue);
    ui.render(Rendering::new(&mut scene).with_time(start));
    let settled = start + Duration::from_secs(2);
    ui.render(Rendering::new(&mut scene).with_time(settled));
    let out = renderer.draw(&mut scene, &mut target).unwrap();
    assert!(out.rendered());
    assert!(!ui.needs_render(), "fill never settled");
    let px = renderer.read_pixels(&mut target).unwrap();
    assert_eq!(pixel(&px, 128, 128), (0, 255, 0, 255), "toggled fill");
}

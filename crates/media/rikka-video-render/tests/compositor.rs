use crate::support::{
    Studio, apply, effect, encode_test_video, engine, framed_project, insert, is_near, level,
    pixel_at, pixels, place, request, square,
};
use rikka_effects::Kind;
use rikka_types::Color;
use rikka_video_project::{Appearance, Edit, EffectSlot, Placement, Project, Redraw, Shader};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn red() -> Color {
    Color::rgb(1.0, 0.0, 0.0)
}

fn with_effects(
    project: &Project,
    clip: rikka_video_project::ClipId,
    slots: Vec<EffectSlot>,
) -> Project {
    apply(
        project,
        Edit::Effects {
            clip,
            effects: slots,
        },
    )
}

#[test]
fn graphics_render_on_black_at_preview_scale() {
    let engine = engine();
    let mut studio = Studio::new(&engine);
    let (project, _) = insert(&Project::new(), square(400.0, red()), 0);

    for (scale, size) in [(0.25, (480, 270)), (0.5, (960, 540))] {
        let composite = studio.compose(&request(project.clone(), 0, scale));
        assert_eq!(composite.picture.dimensions(), size);
        let rgba = pixels(&composite.picture);
        let (centre_x, centre_y) = (size.0 / 2, size.1 / 2);
        assert!(is_near(pixel_at(&rgba, size.0, centre_x, centre_y), RED, 2));
        assert!(is_near(pixel_at(&rgba, size.0, 4, 4), BLACK, 0));
        let edge = (100.0 * scale * 4.0) as u32 / 2;
        assert!(is_near(
            pixel_at(&rgba, size.0, centre_x - edge + 2, centre_y),
            RED,
            2
        ));
        assert!(is_near(
            pixel_at(&rgba, size.0, centre_x - edge - 3, centre_y),
            BLACK,
            0
        ));
        assert!(composite.exact);
    }
}

#[test]
fn footage_shows_playhead_frame_with_effects() {
    let engine = engine();
    let mut studio = Studio::new(&engine);
    let directory = tempfile::tempdir().expect("a folder");
    let Some(media) = encode_test_video(&directory.path().join("greys.mkv"), 64, 48, 10, 40) else {
        return;
    };
    let (project, clip) = place(&framed_project(), media, 1);

    for (frame, index) in [(30, 10), (0, 0), (45, 15)] {
        let composite = studio.compose(&request(project.clone(), frame, 0.25));
        let centre = pixel_at(&pixels(&composite.picture), 480, 240, 135);
        let expected_level = level(index);
        assert!(
            is_near(
                centre,
                [expected_level, expected_level, expected_level, 255],
                4
            ),
            "frame {frame} shows film frame {index}: {centre:?}"
        );
        assert!(composite.exact);
    }

    let smaller = rikka_video_project::Treatment {
        placement: Placement {
            zoom: 0.5,
            ..Placement::default()
        },
        ..*project
            .locate(clip)
            .expect("the clip")
            .1
            .treatment()
            .expect("footage")
    };
    let project = apply(
        &project,
        Edit::Redraw {
            changes: vec![(clip, Appearance::Footage(smaller))],
            by: Redraw::Style,
            at: 0,
        },
    );
    let project = with_effects(
        &project,
        clip,
        vec![EffectSlot::new(effect(
            Kind::GaussianBlur,
            &[("radius", 40.0)],
        ))],
    );
    let composite = studio.compose(&request(project, 30, 0.25));
    let rgba = pixels(&composite.picture);
    assert!(
        pixel_at(&rgba, 480, 147, 135)[0] > 3,
        "the blur spreads past the footage"
    );
    assert!(is_near(pixel_at(&rgba, 480, 10, 135), BLACK, 0));
}

#[test]
fn unreadable_footage_is_reported_offline() {
    let engine = engine();
    let mut studio = Studio::new(&engine);
    let missing =
        rikka_video_project::Media::new("/nowhere/lost.mkv", std::time::Duration::from_secs(4))
            .with_picture(rikka_video_project::Picture {
                width: 640,
                height: 360,
                rate: rikka_video_project::Rate::PAL,
            });
    let (project, clip) = place(&framed_project(), missing, 1);
    let media = project
        .locate(clip)
        .expect("the clip")
        .1
        .media()
        .expect("footage");

    let composite = studio.compose(&request(project, 10, 0.25));
    assert!(composite.offline.contains(&media));
    assert!(is_near(
        pixel_at(&pixels(&composite.picture), 480, 240, 135),
        BLACK,
        0
    ));
}

fn shaded(project: &Project, clip: rikka_video_project::ClipId, shader: Shader) -> Project {
    with_effects(project, clip, vec![EffectSlot::new(shader)])
}

#[test]
fn a_shader_paints_over_its_item_and_moves_with_the_time() {
    let engine = engine();
    let mut studio = Studio::new(&engine);
    let (project, clip) = insert(&Project::new(), square(400.0, red()), 0);
    let halves = Shader::new(
        "Halves",
        "float4 paint(Pixel p) { return float4(0.0, p.uv.x < 0.5 ? 1.0 : 0.0, p.time, 1.0) * p.layer.a; }",
    );
    let project = shaded(&project, clip, halves);
    let mut seen = |frame: i64, scale: f32| {
        let composite = studio.compose(&request(project.clone(), frame, scale));
        let (width, height) = composite.picture.dimensions();
        let rgba = pixels(&composite.picture);
        let edge = (scale * 8.0) as u32;
        [width / 2 - edge, width / 2 + edge].map(|x| pixel_at(&rgba, width, x, height / 2))
    };
    for scale in [0.25, 0.5] {
        let [left, right] = seen(0, scale);
        assert!(is_near(left, [0, 255, 0, 255], 2), "{left:?}");
        assert!(is_near(right, BLACK, 2), "{right:?}");
    }
    let [_, later] = seen(15, 0.25);
    assert!(
        is_near(later, [0, 0, 128, 255], 3),
        "half a second: {later:?}"
    );
}

#[test]
fn a_shader_that_does_not_run_is_an_error() {
    let engine = engine();
    let mut studio = Studio::new(&engine);
    let (project, clip) = insert(&Project::new(), square(400.0, red()), 0);
    let request = request(
        shaded(&project, clip, Shader::new("Odd", "no code")),
        0,
        0.25,
    );
    let inputs = studio.ready_inputs(&request);
    let refused = studio.compositor.compose(&request, 0, &inputs);
    assert!(refused.is_err());
}

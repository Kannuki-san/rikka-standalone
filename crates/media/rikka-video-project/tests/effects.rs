use std::collections::BTreeMap;

use crate::support::{applied, clip, clips_on, inserted, square};
use rikka_effects::{Effect, Kind};
use rikka_video_project::{
    ClipId, Document, Edit, EffectSlot, Key, Process, Project, Shader, Track, save,
};

fn blur(radius: f32) -> Effect {
    let mut effect = Kind::GaussianBlur.default_effect();
    assert!(effect.set("radius", radius));
    effect
}

fn radius(effect: &Process) -> f32 {
    effect.value("radius").expect("a radius")
}

fn growing_blur() -> EffectSlot {
    EffectSlot {
        tracks: BTreeMap::from([(
            "radius".to_owned(),
            Track::new([Key::new(0, 2.0), Key::new(10, 12.0)]),
        )]),
        ..EffectSlot::new(blur(1.0))
    }
}

fn stacked(project: &Project, id: ClipId, effects: Vec<EffectSlot>) -> Project {
    applied(project, Edit::Effects { clip: id, effects })
}

fn square_at_ten() -> (Project, ClipId) {
    inserted(&Project::new(), square(100.0), 10, 40)
}

#[test]
fn effects_follow_splits_and_copies() {
    let (project, id) = square_at_ten();
    let project = stacked(&project, id, vec![growing_blur()]);

    let split = applied(
        &project,
        Edit::Split {
            clips: vec![id],
            at: 15,
        },
    );
    let halves = clips_on(&split, 0);
    assert_eq!(radius(&halves[0].effects_at(14)[0]), 6.0);
    assert_eq!(radius(&halves[1].effects_at(15)[0]), 7.0);
    assert_eq!(radius(&halves[1].effects_at(20)[0]), 12.0);

    let (pasted, applied) = project
        .apply(&Edit::Paste {
            pieces: project.pieces(&[id]),
            at: 100,
            layer: 0,
        })
        .expect("pasting");
    let copy = applied.selected.expect("the copy")[0];
    assert_eq!(clip(&pasted, copy).effects(), clip(&project, id).effects());
}

#[test]
fn a_shader_is_keyed_split_and_kept_like_any_effect() {
    let (project, id) = square_at_ten();
    let mut shader = Shader::new(
        "Glow",
        "float4 paint(Pixel p) { return p.layer * k.power; }",
    );
    shader.knobs.insert("power".to_owned(), 1.0);
    shader.reach = 20.0;
    let slot = EffectSlot {
        tracks: BTreeMap::from([(
            "power".to_owned(),
            Track::new([Key::new(0, 0.0), Key::new(10, 1.0)]),
        )]),
        ..EffectSlot::new(shader)
    };
    let project = stacked(&project, id, vec![slot]);
    let split = applied(
        &project,
        Edit::Split {
            clips: vec![id],
            at: 15,
        },
    );
    let later = &clips_on(&split, 0)[1];
    let shown = &later.effects_at(17)[0];
    assert_eq!(shown.value("power"), Some(0.7));
    let begun = shown.shader().expect("the shader").frame(later.local(17));
    assert_eq!(begun, 7, "its own time runs on over the cut");

    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("glow.rcut");
    save(&split, &path).expect("saving");
    assert_eq!(**Document::open(&path).expect("opening").project(), split);
}

use rikka_humanoid::Anatomy;
use rikka_model_core::NodeId;
use rikka_physics_tailor::{
    AnalyzedPiece, ClothAnalysis, ClothSettings, ClothTuning, FastenerSettings, Preset, Role,
    Strength, VertexKey,
};

use crate::support::miku;

fn first_piece() -> AnalyzedPiece {
    ClothAnalysis::new(miku(), &Anatomy::recognize(miku()), &ClothSettings::new())
        .expect("cloth analysis")
        .pieces()
        .first()
        .expect("miku has cloth")
        .clone()
}

#[test]
fn settings_round_trip_through_json() {
    let mut cloth_settings = ClothSettings::new();
    let vertex = VertexKey::new(NodeId(2), 17);
    cloth_settings.paint_role(vertex, Some(Role::Pinned));
    cloth_settings.paint_spread(vertex, Some(1.5));
    cloth_settings.paint_role(VertexKey::new(NodeId(0), 3), Some(Role::Body));
    let settings = cloth_settings.settings_mut(&first_piece());
    settings.enabled = false;
    settings.preset = Some(Preset::Cape);
    settings.style = Some(Preset::Ribbon.style());
    cloth_settings.set_tuning(ClothTuning {
        sway: 0.8,
        ..ClothTuning::NEUTRAL
    });

    cloth_settings.set_fastener(
        "dress#button",
        FastenerSettings {
            strength: Some(Strength::Newtons(30.0)),
            place: Some(1.5),
        },
    );

    let stored = serde_json::to_string(&cloth_settings).expect("written");
    let read: ClothSettings = serde_json::from_str(&stored).expect("readable");
    assert_eq!(read, cloth_settings);
    assert_eq!(read.paint_at(vertex).spread, Some(1.5));
    assert_eq!(read.fastener("dress#button").place, Some(1.0));
}

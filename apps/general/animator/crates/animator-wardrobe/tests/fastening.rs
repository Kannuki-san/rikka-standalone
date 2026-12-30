use animator_wardrobe::{Closed, FastenerKey, Outfit, OutfitFile, Travel};

const ZIP: &str = "uniform/jacket#zip";

fn key(frame: u32, to: f32) -> FastenerKey {
    FastenerKey {
        fastener: ZIP.to_owned(),
        frame,
        closed: Closed::new(0.0, to),
    }
}

fn unzipping() -> Outfit {
    let mut outfit = Outfit::default();
    outfit.fasteners.insert(key(10, 1.0));
    outfit.fasteners.insert(key(20, 0.0));
    outfit
}

#[test]
fn a_zipper_runs_between_its_keys_and_a_button_snaps() {
    let outfit = unzipping();
    let slides = |frame| outfit.closed(ZIP, frame, Travel::Slides);
    let snaps = |frame| outfit.closed(ZIP, frame, Travel::Snaps);
    assert_eq!(slides(0.0), Closed::WHOLE);
    assert!((slides(15.0).to - 0.5).abs() < 1e-6);
    assert!(slides(20.0).is_open() && slides(90.0).is_open());
    assert_eq!(snaps(19.5), Closed::WHOLE);
    assert!(snaps(20.0).is_open());
    assert_eq!(
        outfit.closed("another", 50.0, Travel::Slides),
        Closed::WHOLE
    );
}

#[test]
fn stretches_that_make_no_sense_are_open() {
    assert!(Closed::new(0.7, 0.2).is_open());
    assert!(Closed::new(f32::NAN, 0.0).is_open());
    assert_eq!(Closed::new(-1.0, 7.0), Closed::WHOLE);
}

#[test]
fn fastener_keys_keep_an_outfit_and_survive_its_file() {
    let outfit = unzipping();
    assert!(!outfit.is_empty() && outfit.is_undressed());
    assert_eq!(outfit.last_frame(), Some(20));
    assert!(outfit.dressing().is_empty());
    let json = serde_json::to_string(&OutfitFile::from_outfit(&outfit)).expect("encodes");
    let file: OutfitFile = serde_json::from_str(&json).expect("decodes");
    assert_eq!(file.outfit().expect("an outfit"), outfit);
}

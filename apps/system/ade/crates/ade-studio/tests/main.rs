use std::process::Command;

use rikka_assist::Manifest;

const STUDIO: &str = env!("CARGO_BIN_EXE_rikka-ade-studio");

#[tokio::test]
async fn each_workshop_describes_its_own_kit() {
    for (workshop, kit) in [
        ("model", "Modeler"),
        ("picture", "Picture"),
        ("video", "Video"),
    ] {
        let manifest = Manifest::read(STUDIO, &[workshop.to_owned()])
            .await
            .unwrap_or_else(|error| panic!("{workshop} does not describe itself: {error}"));
        assert_eq!(manifest.kit(), kit);
        assert!(!manifest.about().is_empty(), "{workshop} says what it does");
    }
}

#[test]
fn nothing_but_ade_opens_a_workshop() {
    for arguments in [
        &[][..],
        &["model"],
        &["--describe"],
        &["--describe", "unknown"],
    ] {
        let ended = Command::new(STUDIO)
            .args(arguments)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .output()
            .expect("the studio starts");
        assert!(!ended.status.success(), "{arguments:?} opened a workshop");
    }
}

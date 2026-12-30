mod queue;

use social_download::file_stem;

#[test]
fn file_stem_keeps_title_and_id_without_path_separators() {
    assert_eq!(
        file_stem("AC/DC: Live? <2026>", "dQw4w9WgXcQ"),
        "AC_DC_ Live_ _2026_ [dQw4w9WgXcQ]"
    );
}

#[test]
fn long_titles_fit_into_a_file_name() {
    let stem = file_stem(&"長い題名".repeat(40), "dQw4w9WgXcQ");
    assert!(format!("{stem} (99).part.mp4").len() <= 255, "{stem}");
    assert!(stem.starts_with("長い題名") && stem.ends_with("[dQw4w9WgXcQ]"));
}

#[test]
fn file_stem_falls_back_to_id_for_empty_titles() {
    assert_eq!(file_stem(" ... ", "BV17x411w7KC"), "BV17x411w7KC");
}

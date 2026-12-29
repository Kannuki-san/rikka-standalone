use std::path::Path;

use rikka_image::Image;
use rikka_types::Color;
use rikka_video_project::{Media, Project};

use crate::support::{Studio, engine, insert, is_near, pixel_at, pixels, place, request, square};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A picture whose left half is clear.
fn paint(path: &Path, color: [u8; 4]) {
    let row = [[0; 4].repeat(32), color.repeat(32)].concat();
    let picture = Image::from_rgba8(64, 36, row.repeat(36)).expect("a picture");
    picture.save(path).expect("saved");
}

#[test]
fn a_still_is_laid_over_the_rest_and_follows_its_file() {
    let engine = engine();
    let mut studio = Studio::new(&engine);
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("half.png");
    paint(&path, RED);

    let (project, _) = insert(
        &Project::new(),
        square(4000.0, Color::rgb(0.0, 0.0, 1.0)),
        0,
    );
    let (project, _) = place(&project, Media::still(&path, 64, 36), 1);
    let mut sides = |round: u64| {
        let asked = request(project.clone(), 20, 0.25).media_round(round);
        let rgba = pixels(&studio.compose(&asked).picture);
        [120, 360].map(|x| pixel_at(&rgba, 480, x, 135))
    };

    let [left, right] = sides(0);
    assert!(
        is_near(left, BLUE, 2),
        "the clear half lets through: {left:?}"
    );
    assert!(is_near(right, RED, 2), "{right:?}");

    paint(&path, GREEN);
    std::fs::File::options()
        .append(true)
        .open(&path)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        })
        .expect("a later time");
    let [_, right] = sides(1);
    assert!(is_near(right, GREEN, 2), "{right:?}");
}

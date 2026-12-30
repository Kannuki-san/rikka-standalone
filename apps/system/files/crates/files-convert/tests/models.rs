use std::path::Path;

use files_convert::{Target, offers};
use rikka_mime::Database;
use rikka_rk3d::Document;

use crate::support::{names, succeeded};

const AVATAR: &str = "../../../../../crates/model/rikka-vrm/assets/avatar.vrm";

#[test]
fn avatars_become_documents() {
    let folder = tempfile::tempdir().expect("scratch folder");
    let source = folder.path().join("avatar.vrm");
    std::fs::copy(AVATAR, &source).expect("copy avatar");

    succeeded(&[&source], Target::Model, "");
    assert_eq!(names(folder.path()), ["avatar.rk3d", "avatar.vrm"]);
    let document = Document::load(folder.path().join("avatar.rk3d")).expect("read document");
    assert!(!document.document.body.expressions.is_empty());
}

#[test]
fn models_become_documents_and_documents_nothing_else() {
    let mime = Database::builtin();
    let offered = |name: &str| {
        let kind = mime.for_file(Path::new(name));
        offers([(name, &kind)])
    };
    assert_eq!(offered("chair.glb"), [Target::Model]);
    assert!(offered("girl.rk3d").is_empty());
}

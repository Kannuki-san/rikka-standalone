use rikka_web::Profile;

use crate::fake::FakeEngine;

#[test]
fn a_kept_profile_waits_for_the_engine_that_leaves_it() {
    let folder = tempfile::tempdir().expect("a profile folder");
    let profile = Profile::Persistent(folder.path().to_owned());

    let (runtime, leaving) = FakeEngine::start_in(profile.clone());
    drop(runtime);
    assert!(!leaving.has_ended(), "the engine takes its time to quit");

    let (_runtime, _engine) = FakeEngine::start_in(profile);
    assert!(leaving.has_ended(), "two engines shared one profile");
}

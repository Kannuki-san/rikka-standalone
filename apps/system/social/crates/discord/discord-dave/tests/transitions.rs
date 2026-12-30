use discord_core::Privacy;
use discord_dave::{Dave, Input, Reply, SILENCE};

use crate::gateway::{CALLER, CHANNEL, GUEST, Gateway, Side, told};

const FRAME: &[u8] = b"an opus frame someone said something in";

fn hears(listener: &mut Side, speaker: u64, frame: &[u8]) -> Option<Vec<u8>> {
    listener
        .dave
        .decrypt(Some(speaker), frame, &mut Vec::new())
        .unwrap()
        .map(|frame| frame.into_owned())
}

fn assert_carries(speaker: &mut Side, user: u64, listener: &mut Side) {
    let sealed = speaker
        .dave
        .encrypt(FRAME)
        .expect("the group has a key")
        .into_owned();
    assert_ne!(sealed, FRAME, "{user} spoke in the clear");
    assert_eq!(hears(listener, user, &sealed).as_deref(), Some(FRAME));
}

fn assert_secured(caller: &mut Side, guest: &mut Side) {
    assert_carries(caller, CALLER, guest);
    assert_carries(guest, GUEST, caller);
    let privacy = caller.dave.privacy();
    assert!(matches!(&privacy, Privacy::EndToEnd { code: Some(_) }));
    assert_eq!(privacy, guest.dave.privacy());
}

#[test]
fn call_is_secured_once_its_transition_is_executed() {
    let gateway = Gateway::new();
    let (mut caller, mut guest) = (gateway.connect(CALLER), gateway.connect(GUEST));
    gateway.introduce(&mut caller, &mut guest, 7);

    assert_eq!(caller.dave.encrypt(FRAME), None);
    for side in [&mut caller, &mut guest] {
        assert_eq!(
            told(&mut side.dave, Input::ExecuteTransition { transition: 7 }),
            []
        );
    }
    assert_secured(&mut caller, &mut guest);
}

#[test]
fn first_transition_secures_call_at_once() {
    let gateway = Gateway::new();
    let (mut caller, mut guest) = (gateway.connect(CALLER), gateway.connect(GUEST));
    gateway.introduce(&mut caller, &mut guest, 0);
    assert_secured(&mut caller, &mut guest);
}

#[test]
fn nothing_is_said_in_the_clear_before_group_has_keys() {
    let mut alone = Gateway::new().connect(CALLER);
    assert_eq!(alone.dave.encrypt(FRAME), None);
    assert_eq!(alone.dave.encrypt(&SILENCE).as_deref(), Some(&SILENCE[..]));
}

#[test]
fn downgraded_call_goes_on_in_the_clear() {
    let gateway = Gateway::new();
    let (mut caller, mut guest) = (gateway.connect(CALLER), gateway.connect(GUEST));
    gateway.introduce(&mut caller, &mut guest, 0);

    let downgrade = Input::PrepareTransition {
        transition: 9,
        version: 0,
    };
    assert_eq!(
        told(&mut caller.dave, downgrade),
        [Reply::TransitionReady(9)]
    );
    assert_ne!(caller.dave.encrypt(FRAME).as_deref(), Some(FRAME));

    told(&mut caller.dave, Input::ExecuteTransition { transition: 9 });
    assert_eq!(caller.dave.encrypt(FRAME).as_deref(), Some(FRAME));
    assert_eq!(caller.dave.privacy(), Privacy::Transport);
}

#[test]
fn call_without_encryption_stays_in_the_clear() {
    let mut replies = Vec::new();
    let mut dave = Dave::new(CALLER, CHANNEL, 0, &mut replies).unwrap();
    assert_eq!(replies, []);
    assert_eq!(dave.encrypt(FRAME).as_deref(), Some(FRAME));
}

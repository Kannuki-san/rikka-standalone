use discord_state::State;
use serde_json::{Value, json};

use crate::support::{START, at, send, signed_in};

fn asked(commands: &[Value]) -> Vec<&Value> {
    commands
        .iter()
        .map(|command| &command["d"]["user_ids"])
        .collect()
}

fn refuse(state: &mut State, opcode: u8) {
    send(
        state,
        "RATE_LIMITED",
        &json!({"opcode": opcode, "retry_after": 30.0, "meta": {"guild_id": "10"}}),
    );
}

#[test]
fn members_are_asked_for_once() {
    let mut state = signed_in("200", &json!([]));
    let first = state.missing_members("10", ["7", "8", "7"].into_iter());
    assert_eq!(asked(&first), [&json!(["7", "8"])]);
    assert!(
        state
            .missing_members("10", ["7", "8"].into_iter())
            .is_empty()
    );
}

#[test]
fn a_refused_request_is_repeated_when_discord_allows_it() {
    let mut state = signed_in("200", &json!([]));
    state.missing_members("10", ["7", "8"].into_iter());
    send(
        &mut state,
        "GUILD_MEMBERS_CHUNK",
        &json!({"guild_id": "10", "members": [{"user": {"id": "7", "username": "ann"}}]}),
    );
    refuse(&mut state, 8);

    assert!(state.missing_members("10", ["9"].into_iter()).is_empty());
    assert!(state.tick(at(START + 29_000)).commands.is_empty());
    let repeated = state.tick(at(START + 30_000)).commands;
    assert_eq!(asked(&repeated), [&json!(["8", "9"])]);
    assert!(state.tick(at(START + 60_000)).commands.is_empty());
}

#[test]
fn members_met_or_gone_while_waiting_are_not_asked_for_again() {
    let mut state = signed_in("200", &json!([]));
    state.missing_members("10", ["7", "8", "9"].into_iter());
    refuse(&mut state, 8);
    send(
        &mut state,
        "GUILD_MEMBER_UPDATE",
        &json!({"guild_id": "10", "user": {"id": "7", "username": "ann"}, "roles": []}),
    );
    send(
        &mut state,
        "GUILD_MEMBER_REMOVE",
        &json!({"guild_id": "10", "user": {"id": "8", "username": "ben"}}),
    );
    let repeated = state.tick(at(START + 30_000)).commands;
    assert_eq!(asked(&repeated), [&json!(["9"])]);
}

#[test]
fn users_nobody_found_and_other_limits_repeat_nothing() {
    let mut state = signed_in("200", &json!([]));
    state.missing_members("10", ["7"].into_iter());
    refuse(&mut state, 3);
    assert!(state.tick(at(START + 30_000)).commands.is_empty());

    send(
        &mut state,
        "GUILD_MEMBERS_CHUNK",
        &json!({"guild_id": "10", "members": [], "not_found": ["7"]}),
    );
    refuse(&mut state, 8);
    assert!(state.tick(at(START + 60_000)).commands.is_empty());
}

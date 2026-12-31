use discord_core::{Channel, ChannelId, Update};
use discord_state::Outcome;
use serde_json::{Value, json};

use crate::support::{FORUM, ME, TEXT, THREAD, send, signed_in, unread_in};

fn read_up_to(message: &str) -> Value {
    json!([{"id": FORUM, "last_message_id": message}, {"id": TEXT, "last_message_id": message}])
}

fn channel(outcome: &Outcome, id: &str) -> Option<Channel> {
    let id: ChannelId = id.parse().unwrap();
    outcome
        .updates
        .iter()
        .rev()
        .find_map(|update| match update {
            Update::Channel(channel) if channel.id == id => Some(channel.clone()),
            _ => None,
        })
}

#[test]
fn a_new_post_marks_its_forum_unread_unless_it_is_mine() {
    let post = |owner: &str, parent: &str| {
        json!({"id": "300", "type": 11, "guild_id": "10", "parent_id": parent, "owner_id": owner,
               "name": "post", "newly_created": true})
    };
    let mut state = signed_in("200", &read_up_to("200"));
    let theirs = send(&mut state, "THREAD_CREATE", &post("7", FORUM));
    assert!(unread_in(&theirs, FORUM).unread);
    let (ack, _) = state.read_to_end(FORUM, None).unwrap();
    assert_eq!(ack.message, "300");

    let mut state = signed_in("200", &read_up_to("200"));
    let mine = send(&mut state, "THREAD_CREATE", &post(ME, FORUM));
    assert!(!unread_in(&mine, FORUM).unread);

    let mut state = signed_in("200", &read_up_to("200"));
    send(&mut state, "THREAD_CREATE", &post("7", TEXT));
    assert!(state.read_to_end(TEXT, None).is_none());
}

#[test]
fn a_thread_list_archives_only_the_threads_it_covers_and_leaves_out() {
    let archived = |sync: &Value| {
        let mut state = signed_in("200", &json!([]));
        let outcome = send(&mut state, "THREAD_LIST_SYNC", sync);
        channel(&outcome, THREAD).is_some_and(|thread| thread.thread.unwrap().archived)
    };
    let listed = json!([{"id": THREAD, "type": 11, "guild_id": "10", "parent_id": TEXT}]);
    let cases = [
        (
            "whole server",
            json!({"guild_id": "10", "threads": []}),
            true,
        ),
        (
            "its channel",
            json!({"guild_id": "10", "channel_ids": [TEXT], "threads": []}),
            true,
        ),
        (
            "another channel",
            json!({"guild_id": "10", "channel_ids": [FORUM], "threads": []}),
            false,
        ),
        (
            "still listed",
            json!({"guild_id": "10", "threads": listed}),
            false,
        ),
    ];
    for (name, sync, expected) in cases {
        assert_eq!(archived(&sync), expected, "{name}");
    }
}

#[test]
fn a_channel_never_forgets_its_newest_message() {
    let mut state = signed_in("200", &read_up_to("150"));
    for last in [Value::Null, json!("180")] {
        send(
            &mut state,
            "CHANNEL_UPDATE",
            &json!({"id": TEXT, "type": 0, "guild_id": "10", "name": "renamed",
                    "last_message_id": last}),
        );
    }
    let (ack, _) = state.read_to_end(TEXT, None).unwrap();
    assert_eq!(ack.message, "200");
}

use discord_core::Update;
use serde_json::{Value, json};

use crate::support::{DIRECT, FORUM, ME, TEXT, THREAD, ready, send, signed_in, started, unread_in};

fn message(channel: &str, author: &str, extra: &Value) -> Value {
    let mut message = json!({
        "id": "300", "channel_id": channel, "type": 0, "content": "hi",
        "author": {"id": author, "username": "someone"},
    });
    if channel != DIRECT {
        message["guild_id"] = json!("10");
    }
    for (key, value) in extra.as_object().unwrap() {
        message[key] = value.clone();
    }
    message
}

fn behind() -> Value {
    json!([TEXT, THREAD, FORUM].map(|channel| json!({"id": channel, "last_message_id": "100"})))
}

#[test]
fn mentions_count_as_discord_counts_them() {
    let muted = |guild: Value, channel: &str| {
        json!({"user_guild_settings": [
            {"guild_id": guild, "channel_overrides": [{"channel_id": channel, "muted": true}]}
        ]})
    };
    let bond = |kind: u8, ignored: bool| {
        json!({"relationships": [
            {"id": "7", "type": kind, "user_id": "7", "user_ignored": ignored}
        ]})
    };
    let every_message = json!({"notification_settings": {"flags": 1 << 5}});
    let me = json!({"mentions": [{"id": ME}]});
    let none = json!({});
    let cases = [
        ("direct message", &none, DIRECT, &none, 1),
        (
            "muted direct message",
            &muted(Value::Null, DIRECT),
            DIRECT,
            &none,
            0,
        ),
        (
            "mention in a muted direct",
            &muted(Value::Null, DIRECT),
            DIRECT,
            &me,
            1,
        ),
        ("blocked author", &bond(2, false), DIRECT, &none, 0),
        ("ignored friend", &bond(1, true), DIRECT, &me, 0),
        (
            "someone left the group",
            &none,
            DIRECT,
            &json!({"type": 2}),
            0,
        ),
        ("server message", &none, TEXT, &none, 0),
        ("mention in a server", &none, TEXT, &me, 1),
        ("every message counts", &every_message, TEXT, &none, 1),
    ];
    for (name, account, channel, extra, expected) in cases {
        let mut start = ready("200", &json!([]));
        for (key, value) in account.as_object().unwrap() {
            start[key] = value.clone();
        }
        let (mut state, _) = started(&start);
        let outcome = send(&mut state, "MESSAGE_CREATE", &message(channel, "7", extra));
        assert_eq!(unread_in(&outcome, channel).mentions, expected, "{name}");
    }
}

#[test]
fn an_unignored_person_counts_again() {
    let mut state = signed_in("200", &json!([]));
    let ignored = json!({"id": "7", "type": 1, "user_ignored": true});
    let heard = json!({"id": "7", "type": 1, "user_ignored": false});
    for (relationship, expected) in [(ignored, 0), (heard, 1)] {
        send(&mut state, "RELATIONSHIP_UPDATE", &relationship);
        let outcome = send(
            &mut state,
            "MESSAGE_CREATE",
            &message(DIRECT, "7", &json!({})),
        );
        assert_eq!(unread_in(&outcome, DIRECT).mentions, expected);
    }
}

#[test]
fn my_messages_read_their_channel_but_my_poll_results_do_not() {
    let reads = json!([{"id": TEXT, "last_message_id": "200"}]);
    for (kind, unread) in [(0, false), (46, true)] {
        let mut state = signed_in("200", &reads);
        let mine = message(TEXT, ME, &json!({"type": kind}));
        let outcome = send(&mut state, "MESSAGE_CREATE", &mine);
        assert_eq!(unread_in(&outcome, TEXT).unread, unread, "type {kind}");
    }
}

#[test]
fn acks_from_other_clients_keep_counts_they_leave_out() {
    let reads = json!([{"id": TEXT, "last_message_id": "100", "mention_count": 3}]);
    let cases = [
        ("read to the end", json!({"message_id": "200"}), 0),
        ("read halfway", json!({"message_id": "150"}), 3),
        (
            "counted",
            json!({"message_id": "150", "mention_count": 1}),
            1,
        ),
        ("rewound", json!({"message_id": "50", "manual": true}), 3),
    ];
    for (name, ack, mentions) in cases {
        let mut state = signed_in("200", &reads);
        let mut ack = ack;
        ack["channel_id"] = json!(TEXT);
        let outcome = send(&mut state, "MESSAGE_ACK", &ack);
        assert_eq!(unread_in(&outcome, TEXT).mentions, mentions, "{name}");
    }
    let mut state = signed_in("200", &reads);
    let other = json!({"ack_type": 2, "channel_id": TEXT, "message_id": "200"});
    assert!(send(&mut state, "MESSAGE_ACK", &other).updates.is_empty());
}

#[test]
fn channels_stay_quiet_where_only_mentions_mark_them() {
    let own = |channel: &str, flags: u64| {
        json!({"guild_id": "10",
               "channel_overrides": [{"channel_id": channel, "flags": flags}]})
    };
    let separate = json!({"flags": 1 << 4});
    let none = json!({});
    let cases = [
        (
            "nothing chosen",
            json!({"guild_id": "10"}),
            &none,
            TEXT,
            false,
        ),
        (
            "server: mentions",
            json!({"guild_id": "10", "flags": 1 << 12}),
            &none,
            TEXT,
            true,
        ),
        ("channel: mentions", own(TEXT, 1 << 9), &none, TEXT, true),
        ("parent: mentions", own(TEXT, 1 << 9), &none, THREAD, true),
        (
            "channel overrules server",
            json!({"guild_id": "10", "flags": 1 << 12,
                   "channel_overrides": [{"channel_id": TEXT, "flags": 1 << 10}]}),
            &none,
            TEXT,
            false,
        ),
        (
            "forum: no new posts",
            own(FORUM, 1 << 13),
            &none,
            FORUM,
            true,
        ),
        (
            "follows notifications",
            json!({"guild_id": "10", "message_notifications": 1}),
            &separate,
            TEXT,
            true,
        ),
        (
            "notifications kept apart",
            json!({"guild_id": "10", "message_notifications": 1}),
            &none,
            TEXT,
            false,
        ),
    ];
    for (name, settings, account, channel, quiet) in cases {
        let mut state = signed_in("200", &behind());
        send(&mut state, "NOTIFICATION_SETTINGS_UPDATE", account);
        let outcome = send(&mut state, "USER_GUILD_SETTINGS_UPDATE", &settings);
        let shown = unread_in(&outcome, channel);
        assert_eq!((shown.unread, shown.quiet), (true, quiet), "{name}");
    }
}

#[test]
fn quietness_follows_the_server_level_and_joining_a_thread() {
    let mut state = signed_in("200", &behind());
    send(
        &mut state,
        "NOTIFICATION_SETTINGS_UPDATE",
        &json!({"flags": 1 << 4}),
    );

    let left = send(
        &mut state,
        "THREAD_MEMBERS_UPDATE",
        &json!({"id": THREAD, "guild_id": "10", "removed_member_ids": [ME]}),
    );
    assert!(unread_in(&left, THREAD).quiet);
    let joined = send(
        &mut state,
        "THREAD_MEMBER_UPDATE",
        &json!({"id": THREAD, "guild_id": "10"}),
    );
    assert!(!unread_in(&joined, THREAD).quiet);

    let lowered = send(
        &mut state,
        "GUILD_UPDATE",
        &json!({"id": "10", "name": "Home", "default_message_notifications": 1}),
    );
    assert!(unread_in(&lowered, TEXT).quiet);
}

#[test]
fn a_quiet_channel_is_still_read_with_its_server() {
    let mut start = ready("200", &behind());
    start["user_guild_settings"] = json!([{"guild_id": "10", "flags": 1 << 12}]);
    let (mut state, outcome) = started(&start);
    let quiet = outcome.updates.iter().any(|update| match update {
        Update::Ready(ready) => ready.unread.iter().any(|unread| unread.quiet),
        _ => false,
    });
    assert!(quiet);
    let mut read: Vec<String> = state
        .read_guild("10")
        .0
        .into_iter()
        .map(|ack| ack.channel)
        .collect();
    read.sort();
    assert_eq!(read, [TEXT, THREAD, FORUM]);
}

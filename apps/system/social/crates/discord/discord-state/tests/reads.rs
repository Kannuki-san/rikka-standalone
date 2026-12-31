use discord_core::{ChannelId, MessageId, Unread};
use discord_state::Ack;
use serde_json::json;

use crate::support::{DIRECT, FORUM, TEXT, THREAD, signed_in, unreads};

#[test]
fn reading_to_the_end_never_moves_the_read_marker_back() {
    let read = |message: &str, mentions: u32| json!([{"id": TEXT, "last_message_id": message, "mention_count": mentions}]);
    let cases = [
        ("nothing new", read("200", 0), Some("200"), None),
        (
            "newest message was deleted",
            read("200", 0),
            Some("150"),
            None,
        ),
        ("every message was deleted", read("200", 0), None, None),
        (
            "read past the known newest",
            read("250", 0),
            Some("200"),
            None,
        ),
        (
            "unread message was deleted",
            read("100", 0),
            Some("150"),
            Some("200"),
        ),
        ("unread message", read("100", 0), Some("200"), Some("200")),
        (
            "history is ahead of the channel",
            read("200", 0),
            Some("300"),
            Some("300"),
        ),
        (
            "mention is left over",
            read("200", 1),
            Some("150"),
            Some("200"),
        ),
        ("never read", json!([]), Some("150"), Some("200")),
    ];
    for (name, reads, seen, expected) in cases {
        let mut state = signed_in("200", &reads);
        let answer = state.read_to_end(TEXT, seen);
        let acked = answer.as_ref().map(|(ack, _)| ack.message.as_str());
        assert_eq!(acked, expected, "{name}");
        if let Some((ack, outcome)) = &answer {
            let shown = Unread {
                channel: ChannelId::new(20),
                unread: false,
                quiet: false,
                mentions: 0,
                last_read: ack.message.parse::<MessageId>().ok(),
            };
            assert_eq!(unreads(outcome), [shown], "{name}");
        }
        assert!(state.read_to_end(TEXT, seen).is_none(), "{name}, again");
    }
}

#[test]
fn acks_carry_the_flags_of_their_channel() {
    for (channel, flags) in [(TEXT, 1), (THREAD, 3), (DIRECT, 0)] {
        let mut state = signed_in("200", &json!([]));
        let (ack, _) = state.read_to_end(channel, Some("200")).unwrap();
        assert_eq!(
            ack,
            Ack {
                channel: channel.to_owned(),
                message: "200".to_owned(),
                flags,
            }
        );
    }
}

#[test]
fn marking_unread_rewinds_until_the_channel_is_read_again() {
    let reads = json!([{"id": DIRECT, "last_message_id": "200"}]);
    let mut state = signed_in("200", &reads);
    let (ack, outcome) = state.mark_unread(DIRECT, "150", 2).unwrap();
    assert_eq!(ack.message, "150");
    let shown = Unread {
        channel: ChannelId::new(30),
        unread: true,
        quiet: false,
        mentions: 2,
        last_read: Some(MessageId::new(150)),
    };
    assert_eq!(unreads(&outcome), [shown]);
    let (ack, _) = state.read_to_end(DIRECT, Some("200")).unwrap();
    assert_eq!(ack.message, "200");
}

#[test]
fn reading_a_guild_acks_only_its_unread_channels() {
    let reads = json!([
        {"id": TEXT, "last_message_id": "200"},
        {"id": THREAD, "last_message_id": "100"},
        {"id": FORUM, "last_message_id": "200"},
        {"id": DIRECT, "last_message_id": "100"}
    ]);
    let mut state = signed_in("200", &reads);
    let (acks, outcome) = state.read_guild("10");
    let acked: Vec<_> = acks
        .iter()
        .map(|ack| (ack.channel.as_str(), ack.message.as_str()))
        .collect();
    assert_eq!(acked, [(THREAD, "200")]);
    assert_eq!(unreads(&outcome).len(), 1);
    assert!(state.read_guild("10").0.is_empty());
}

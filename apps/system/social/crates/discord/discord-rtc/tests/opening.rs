use std::sync::Arc;

use discord_core::{ChannelId, Error, UserId, VoiceEvent, VoiceEvents, VoiceSink};
use discord_rtc::{Connection, Endpoint, Role};

fn endpoint(host: &str) -> Endpoint {
    Endpoint {
        endpoint: host.to_owned(),
        token: "secret-token".to_owned(),
        server: 1,
        channel: ChannelId::new(2),
        group: 2,
        user: UserId::new(3),
        session: "secret-session".to_owned(),
    }
}

fn connection() -> (Arc<Connection>, VoiceEvents) {
    let (sink, events) = VoiceSink::new();
    (Arc::new(Connection::new(Role::Voice, sink)), events)
}

fn wait_for<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(work)
}

#[test]
fn endpoint_debug_hides_secrets() {
    let shown = format!("{:?}", endpoint("voice.discord.media"));
    assert!(!shown.contains("secret"));
}

#[test]
fn invalid_endpoint_host_fails_to_open() {
    for host in ["", "host/path", "host?query"] {
        let (connection, _events) = connection();
        let result = wait_for(connection.open(endpoint(host)));
        assert!(matches!(result, Err(Error::Voice(_))), "{host:?}");
    }
}

#[test]
fn only_newest_move_can_end_call() {
    let (connection, mut events) = connection();
    let first = connection.reopen(endpoint("first/unreachable"));
    let second = connection.reopen(endpoint("second/unreachable"));

    wait_for(first);
    assert!(!connection.has_ended(), "a given up move ended the call");
    assert!(events.try_recv().is_err());

    wait_for(second);
    assert!(connection.has_ended());
    assert!(matches!(
        events.try_recv(),
        Ok(VoiceEvent::Ended(Some(Error::Voice(_))))
    ));
}

#[test]
fn ended_call_never_moves_or_ends_again() {
    let (connection, mut events) = connection();
    let moving = connection.reopen(endpoint("moving/unreachable"));

    assert!(connection.end(None));
    assert!(!connection.end(None));
    assert_eq!(events.try_recv().ok(), Some(VoiceEvent::Ended(None)));

    wait_for(moving);
    wait_for(connection.reopen(endpoint("later/unreachable")));
    assert!(events.try_recv().is_err());
}

#[test]
fn suspended_call_goes_on() {
    let (connection, mut events) = connection();
    let moving = connection.reopen(endpoint("moving/unreachable"));
    connection.suspend();
    wait_for(moving);
    assert!(!connection.has_ended());
    assert!(events.try_recv().is_err());
}

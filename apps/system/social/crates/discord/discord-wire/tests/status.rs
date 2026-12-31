use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use discord_core::Status;
use discord_wire::{Coverage, CustomStatus, Preloaded, StatusSettings, StringValue};
use prost::Message;

const SHOWS_GAME: [u8; 4] = [0x1a, 0x02, 0x08, 0x01];
const EXPIRES: [u8; 9] = [0x21, 7, 0, 0, 0, 0, 0, 0, 0];

fn custom() -> CustomStatus {
    CustomStatus {
        text: "away for lunch".to_owned(),
        emoji_id: 0,
        emoji_name: "🍜".to_owned(),
        expires_at_ms: 0,
    }
}

fn settings() -> Preloaded {
    let mut status = StatusSettings {
        status: Some(StringValue {
            value: "online".to_owned(),
        }),
        custom_status: Some(custom()),
    }
    .encode_to_vec();
    status.extend_from_slice(&SHOWS_GAME);
    status.extend_from_slice(&EXPIRES);
    Preloaded {
        presence: Some(status),
        ..Preloaded::default()
    }
}

#[test]
fn a_new_status_keeps_every_other_status_setting() {
    let patch = settings().status_patch(Status::Busy).unwrap();
    let written = Preloaded::decode_base64(&patch);

    assert_eq!(written.status(), Some(Status::Busy));
    assert_eq!(written.custom_status(1), Some(custom()));
    let kept = written.presence.unwrap();
    assert!(kept.windows(SHOWS_GAME.len()).any(|at| at == SHOWS_GAME));
    assert!(!kept.windows(EXPIRES.len()).any(|at| at == EXPIRES));
}

#[test]
fn unreadable_status_settings_are_never_overwritten() {
    let damaged = Preloaded {
        presence: Some(vec![0xff]),
        ..Preloaded::default()
    };
    assert_eq!(damaged.status_patch(Status::Idle), None);
}

#[test]
fn a_partial_update_can_take_the_custom_status_away() {
    let mut held = settings();
    let cleared = StatusSettings {
        status: Some(StringValue {
            value: "idle".to_owned(),
        }),
        custom_status: None,
    };
    let update = Preloaded {
        presence: Some(cleared.encode_to_vec()),
        ..Preloaded::default()
    };
    let sent = STANDARD.encode(update.encode_to_vec());

    held.absorb(Preloaded::decode_base64(&sent), Coverage::Partial);

    assert_eq!(held.status(), Some(Status::Idle));
    assert_eq!(held.custom_status(1), None);
}

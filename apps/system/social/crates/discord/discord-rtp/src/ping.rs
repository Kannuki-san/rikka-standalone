const PING_LEN: usize = 8;

const REQUEST: u32 = 0x1337_CAFE;

/// The packet that keeps the way to a voice server open.
#[must_use]
pub fn ping(sequence: u32) -> [u8; PING_LEN] {
    let mut packet = [0; PING_LEN];
    packet[..4].copy_from_slice(&REQUEST.to_be_bytes());
    packet[4..].copy_from_slice(&sequence.to_be_bytes());
    packet
}

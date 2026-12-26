use rikka_nt_kernel::subsystem::Presence;

use crate::messages::{Parcel, notify, post};
use crate::session::Session;

const DEVICE_CHANGE: u32 = 0x219;

pub(crate) fn tree_changed(session: &Session) {
    const TREE_CHANGED: u64 = 7;
    let tops = session.windows.lock().top_levels();
    for top in tops {
        post(session, top, DEVICE_CHANGE, TREE_CHANGED, 0);
    }
    session.input.gamepads.update(session);
}

pub(crate) fn volume_changed(session: &Session, letter: char, presence: Presence) {
    const ARRIVED: u64 = 0x8000;
    const LEFT: u64 = 0x8004;
    const LEN: u32 = 0x14;
    const IS_VOLUME: u32 = 2;
    let what = match presence {
        Presence::Arrived => ARRIVED,
        Presence::Left => LEFT,
    };
    let mask = 1 << (u32::from(letter) - u32::from('A'));
    let volume: Vec<u8> = [LEN, IS_VOLUME, 0, mask, 0]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let parcel = Parcel::of_device(DEVICE_CHANGE, what, volume);
    let tops = session.windows.lock().top_levels();
    for top in tops {
        notify(session, top, parcel.clone());
    }
}

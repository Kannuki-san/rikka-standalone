use rikka_nt_abi::NtStatus;

use crate::cpu::User;
use crate::services::Fields;
use crate::services::arguments::Reply;

pub(crate) const CHANGE_STAMP: u64 = 1;

const SET_BY_USER: u32 = 8;
const DISABLED: u32 = 1 << 4;
const ENABLED: u32 = 2 << 4;
const FIRST_QUESTION: u32 = 1;

const CHANGED_FEATURES: [(u32, u32); 5] = [
    (0x0345_d36a, ENABLED),
    (0x0362_77b9, ENABLED),
    (0x02e3_0a37, ENABLED),
    (0x02f2_9a04, ENABLED),
    (0x03aa_760f, DISABLED),
];

pub(super) fn query(
    from: User<u32>,
    from_len: u32,
    to: User<u8>,
    len: u32,
    returned: User<u32>,
) -> Reply {
    if from_len < 8 {
        return Err(NtStatus::INFO_LENGTH_MISMATCH);
    }
    let feature = from.at(FIRST_QUESTION as usize).read()?;
    let state = CHANGED_FEATURES
        .iter()
        .find(|(changed, _)| *changed == feature)
        .map(|(_, state)| *state);
    let fields = Fields::default().word(CHANGE_STAMP);
    let fields = match state {
        Some(state) => fields.half(feature).half(SET_BY_USER | state).word(0),
        None => fields.word(0).word(0),
    };
    fields.reply(to, len, returned)?;
    if state.is_some() {
        Ok(NtStatus::SUCCESS)
    } else {
        Err(NtStatus::NOT_FOUND)
    }
}

use rand::Rng;

const CALL_ID_BYTES: usize = 12;

pub fn uuid() -> String {
    rikka_types::uuid::v4(bytes())
}

pub(crate) fn call_id() -> String {
    format!(
        "call_{}",
        rikka_types::hex::encode(bytes::<CALL_ID_BYTES>())
    )
}

pub fn bytes<const N: usize>() -> [u8; N] {
    let mut data = [0_u8; N];
    rand::rng().fill_bytes(&mut data);
    data
}

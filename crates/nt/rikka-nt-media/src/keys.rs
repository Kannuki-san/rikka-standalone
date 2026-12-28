use rikka_nt_com::Guid;

pub(crate) const MAJOR_TYPE: Guid = Guid::new("48eba18e-f8c9-4687-bf11-0a74c9f96a8f");
pub(crate) const SUBTYPE: Guid = Guid::new("f7e34c9a-42e8-4714-b74b-cb29d72c35e5");
pub(crate) const ALL_INDEPENDENT: Guid = Guid::new("c9173739-5e56-461c-b713-46fb995cb95f");
pub(crate) const FIXED_SIZE: Guid = Guid::new("b8ebefaf-b718-4e04-b0a9-116775e3321b");
pub(crate) const SAMPLE_SIZE: Guid = Guid::new("dad3ab78-1990-408b-bce2-eba673dacc10");
pub(crate) const USER_DATA: Guid = Guid::new("b6bc765f-4c3b-40a4-bd51-2535b66fe09d");

pub(crate) const FRAME_SIZE: Guid = Guid::new("1652c33d-d6b2-4012-b834-72030849a37d");
pub(crate) const FRAME_RATE: Guid = Guid::new("c459a2e8-3d2c-4e44-b132-fee5156c7bb0");
pub(crate) const PIXEL_ASPECT: Guid = Guid::new("c6376a1e-8d0a-4027-be45-6d9a0ad39bb6");
pub(crate) const INTERLACE_MODE: Guid = Guid::new("e2724bb8-e676-4806-b4b2-a8d6efb44ccd");
pub(crate) const DEFAULT_STRIDE: Guid = Guid::new("644b4e48-1e02-4516-b0eb-c01ca9d49ac6");
pub(crate) const DISPLAY_APERTURE: Guid = Guid::new("d7388766-18fe-48c6-a177-ee894867c8c4");
pub(crate) const SEQUENCE_HEADER: Guid = Guid::new("3c036de7-3ad0-4c9e-9216-ee6d6ac21cb3");
pub(crate) const TRANSFER_FUNCTION: Guid = Guid::new("5fb0fce9-be5c-4935-a811-ec838f8eed93");
pub(crate) const PRIMARIES: Guid = Guid::new("dbfbe4d7-0740-4ee0-8192-850ab0e21935");
pub(crate) const MATRIX: Guid = Guid::new("3e23d450-2c75-4d25-a00e-b91670d12327");
pub(crate) const NOMINAL_RANGE: Guid = Guid::new("c21b8ee5-b956-4071-8daf-325edf5cab11");

pub(crate) const CHANNELS: Guid = Guid::new("37e48bf5-645e-4c5b-89de-ada9e29b696a");
pub(crate) const SAMPLES_PER_SECOND: Guid = Guid::new("5faeeae7-0290-4c31-9e8a-c534f68d9dba");
pub(crate) const BYTES_PER_SECOND: Guid = Guid::new("1aab75c8-cfef-451c-ab95-ac034b8e1731");
pub(crate) const BLOCK_ALIGNMENT: Guid = Guid::new("322de230-9eeb-43bd-ab7a-ff412251541d");
pub(crate) const BITS_PER_SAMPLE: Guid = Guid::new("f2deb57f-40fa-4764-aa33-ed4f2d1ff669");
pub(crate) const CHANNEL_MASK: Guid = Guid::new("55fb5765-644a-4caf-8479-938983bb1588");
pub(crate) const PAYLOAD_TYPE: Guid = Guid::new("bfbabe79-7434-4d1c-94f0-72a3b9e17188");

pub(crate) const LOW_LATENCY: Guid = Guid::new("9c27891a-ed7a-40e1-88e8-b22727a024ee");

pub(crate) const USES_DIRECT3D: Guid = Guid::new("206b4fc8-fcf9-4c51-afe3-9764369e33a0");
pub(crate) const BIND_FLAGS: Guid = Guid::new("eacf97ad-065c-4408-bee3-fdcbfd128be2");
pub(crate) const USAGE: Guid = Guid::new("e85fe442-2ca3-486e-a9c7-109dda609880");
pub(crate) const SHARED: Guid = Guid::new("7b8f32c3-6d96-4b89-9203-dd38b61414f3");
pub(crate) const SHARED_WITHOUT_MUTEX: Guid = Guid::new("39dbd44d-2e44-4931-a4c8-352d3dc42115");
pub(crate) const LEAST_SAMPLES: Guid = Guid::new("851745d5-c3d6-476d-9527-498ef2d10d18");

pub(crate) const CLEAN_POINT: Guid = Guid::new("9cdf01d8-a0f0-43ba-b077-eaa06cbd728a");
pub(crate) const INTERLACED: Guid = Guid::new("b1d5830a-deb8-40e3-90fa-389943716461");
pub(crate) const BOTTOM_FIELD_FIRST: Guid = Guid::new("941ce0a3-6ae3-4dda-9a08-a64298340617");

pub(crate) const VIDEO: Guid = Guid::new("73646976-0000-0010-8000-00aa00389b71");
pub(crate) const AUDIO: Guid = Guid::new("73647561-0000-0010-8000-00aa00389b71");

pub(crate) const fn numbered(number: u32) -> Guid {
    let mut identifier = VIDEO;
    let number = number.to_le_bytes();
    let mut index = 0;
    while index < number.len() {
        identifier.0[index] = number[index];
        index += 1;
    }
    identifier
}

pub(crate) const fn lettered(letters: &[u8; 4]) -> Guid {
    numbered(u32::from_le_bytes(*letters))
}

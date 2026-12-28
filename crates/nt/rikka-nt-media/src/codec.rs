use rikka_nt_com::Guid;

use crate::keys::{AUDIO, VIDEO, lettered, numbered};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Codec {
    H264,
    Mpeg2,
    Mpeg1,
    Hevc,
    Vp9,
    Av1,
    Mp2,
    Ac3,
    Eac3,
    Aac,
    AacLatm,
    AmrNarrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Framing {
    Whole,
    Prefixed,
    Pieces,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Accepted {
    pub(crate) subtype: Guid,
    pub(crate) codec: Codec,
    pub(crate) framing: Framing,
}

const fn whole(subtype: Guid, codec: Codec) -> Accepted {
    Accepted {
        subtype,
        codec,
        framing: Framing::Whole,
    }
}

const fn pieces(subtype: Guid, codec: Codec) -> Accepted {
    Accepted {
        subtype,
        codec,
        framing: Framing::Pieces,
    }
}

const fn prefixed(subtype: Guid, codec: Codec) -> Accepted {
    Accepted {
        subtype,
        codec,
        framing: Framing::Prefixed,
    }
}

#[derive(Debug)]
pub(crate) struct Class {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) accepted: &'static [Accepted],
    pub(crate) is_registered: bool,
}

impl Class {
    pub(crate) fn is_for_sound(&self) -> bool {
        matches!(
            self.accepted[0].codec,
            Codec::Mp2 | Codec::Ac3 | Codec::Eac3 | Codec::Aac | Codec::AacLatm | Codec::AmrNarrow
        )
    }

    pub(crate) fn major_type(&self) -> Guid {
        if self.is_for_sound() { AUDIO } else { VIDEO }
    }
}

pub(crate) const RAW_AAC: Guid = numbered(0xff);
pub(crate) const AAC: Guid = numbered(0x1610);

const MPEG2_PICTURES: Guid = Guid::new("e06d8026-db46-11cf-b4d1-00805f6cbbea");

pub(crate) const CLASSES: [Class; 7] = [
    Class {
        id: "62ce7e72-4c71-4d20-b15d-452831a87d9d",
        name: "Microsoft H264 Video Decoder MFT",
        accepted: &[
            whole(lettered(b"H264"), Codec::H264),
            pieces(
                Guid::new("3f40f4f0-5622-4ff8-b6d8-a17a584bee5e"),
                Codec::H264,
            ),
        ],
        is_registered: true,
    },
    Class {
        id: "2d709e52-123f-49b5-9cbc-9af5cde28fb9",
        name: "Microsoft MPEG Video Decoder MFT",
        accepted: &[
            pieces(MPEG2_PICTURES, Codec::Mpeg2),
            pieces(lettered(b"MPG1"), Codec::Mpeg1),
        ],
        is_registered: true,
    },
    Class {
        id: "32d186a7-218f-4c75-8876-dd77273a8999",
        name: "Microsoft AAC Audio Decoder MFT",
        accepted: &[
            whole(AAC, Codec::Aac),
            whole(RAW_AAC, Codec::Aac),
            pieces(numbered(0x1600), Codec::Aac),
        ],
        is_registered: true,
    },
    Class {
        id: "265011ae-5481-4f77-a295-abb6ffe8d63e",
        name: "MS AMRNB Decoder MFT",
        accepted: &[
            whole(numbered(0x7361), Codec::AmrNarrow),
            whole(
                Guid::new("726d6173-767a-494d-b478-f29d25dc9037"),
                Codec::AmrNarrow,
            ),
        ],
        is_registered: true,
    },
    Class {
        id: "420a51a3-d605-430c-b4fc-45274fa6c562",
        name: "HEVC Video Decoder MFT",
        accepted: &[
            whole(lettered(b"HEVC"), Codec::Hevc),
            pieces(lettered(b"HEVS"), Codec::Hevc),
        ],
        is_registered: false,
    },
    Class {
        id: "8ccd6d7b-7b0e-4f3c-9d63-6a3c1f0e5a21",
        name: "VP9 Video Decoder MFT",
        accepted: &[whole(lettered(b"VP90"), Codec::Vp9)],
        is_registered: false,
    },
    Class {
        id: "5b2f7a64-1d0b-4c1e-a7f5-0e6f8f1b9d37",
        name: "AV1 Video Decoder MFT",
        accepted: &[whole(lettered(b"AV01"), Codec::Av1)],
        is_registered: false,
    },
];

pub(crate) const PICTURE_FILTER: Class = Class {
    id: "212690fb-83e5-4526-8fd7-74478b7939cd",
    name: "Microsoft DTV-DVD Video Decoder",
    accepted: &[
        pieces(lettered(b"H264"), Codec::H264),
        pieces(lettered(b"h264"), Codec::H264),
        pieces(lettered(b"X264"), Codec::H264),
        pieces(lettered(b"x264"), Codec::H264),
        prefixed(lettered(b"AVC1"), Codec::H264),
        prefixed(lettered(b"avc1"), Codec::H264),
        pieces(MPEG2_PICTURES, Codec::Mpeg2),
        pieces(
            Guid::new("e436eb81-524f-11ce-9f53-0020af0ba770"),
            Codec::Mpeg1,
        ),
    ],
    is_registered: true,
};

pub(crate) const SOUND_FILTER: Class = Class {
    id: "e1f1a0b8-beee-490d-ba7c-066c40b5e2b9",
    name: "Microsoft DTV-DVD Audio Decoder",
    accepted: &[
        whole(AAC, Codec::Aac),
        whole(RAW_AAC, Codec::Aac),
        pieces(numbered(0x1600), Codec::Aac),
        pieces(numbered(0x50), Codec::Mp2),
        pieces(
            Guid::new("e06d802b-db46-11cf-b4d1-00805f6cbbea"),
            Codec::Mp2,
        ),
        pieces(
            Guid::new("e06d802c-db46-11cf-b4d1-00805f6cbbea"),
            Codec::Ac3,
        ),
        pieces(numbered(0x2000), Codec::Ac3),
        pieces(
            Guid::new("a7fb87af-2d02-42fb-a4d4-05cd93843bdd"),
            Codec::Eac3,
        ),
    ],
    is_registered: true,
};

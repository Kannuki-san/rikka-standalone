use rikka_video::LiveCodec;

#[derive(Debug)]
pub(crate) struct Kind {
    pub(crate) codec: LiveCodec,
    pub(crate) name: &'static str,
    pub(crate) software: &'static str,
    pub(crate) media_type: &'static str,
    pub(crate) is_mpeg: bool,
}

pub(crate) const KINDS: [Kind; 4] = [
    Kind {
        codec: LiveCodec::H264,
        name: "c2.rikka.avc.decoder",
        software: "c2.android.avc.decoder",
        media_type: "video/avc",
        is_mpeg: true,
    },
    Kind {
        codec: LiveCodec::Hevc,
        name: "c2.rikka.hevc.decoder",
        software: "c2.android.hevc.decoder",
        media_type: "video/hevc",
        is_mpeg: true,
    },
    Kind {
        codec: LiveCodec::Vp9,
        name: "c2.rikka.vp9.decoder",
        software: "c2.android.vp9.decoder",
        media_type: "video/x-vnd.on2.vp9",
        is_mpeg: false,
    },
    Kind {
        codec: LiveCodec::Av1,
        name: "c2.rikka.av1.decoder",
        software: "c2.android.av1-dav1d.decoder",
        media_type: "video/av01",
        is_mpeg: false,
    },
];

pub(crate) fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.name == name)
}

pub(super) const DIRECT_DRAW: [u32; 5] = [0b101, 0x1c, 0, 0b11, 0];

mod at {
    pub(super) const DEVICE: usize = 7;
    pub(super) const PRIMITIVES: usize = 8;
    pub(super) const TEXTURE_FILTERS: usize = 16;
    pub(super) const TEXTURE_ADDRESSES: usize = 19;
    pub(super) const TEXTURE_WIDTH: usize = 22;
    pub(super) const TEXTURE_HEIGHT: usize = 23;
    pub(super) const TEXTURE_REPEAT: usize = 25;
    pub(super) const TEXTURE_ASPECT: usize = 26;
    pub(super) const ANISOTROPY: usize = 27;
    pub(super) const GREATEST_W: usize = 28;
    pub(super) const BAND: usize = 29;
    pub(super) const TEXTURE_OPERATIONS: usize = 36;
    pub(super) const STAGES: usize = 37;
    pub(super) const TEXTURES: usize = 38;
    pub(super) const VERTICES: usize = 39;
    pub(super) const LIGHTS: usize = 40;
    pub(super) const PLANES: usize = 41;
    pub(super) const MATRICES: usize = 42;
}

pub(super) fn first_version(known: &[u32]) -> Vec<u32> {
    const LEN: u32 = 192;
    const DESCRIPTION_LEN: u32 = 172;
    const PRIMITIVES_LEN: u32 = 56;
    const IS_COMPLETE: u32 = 0x7ff;
    const RGB: u32 = 2;
    const CLIPS: u32 = 1;
    const LIGHTS: u32 = 0b1111;
    const BLENDS: u32 = 0xff;
    const OLD_FILTERS: u32 = 0x3f;
    const DEPTHS: u32 = 0x700;
    let mut words = vec![
        LEN,
        DESCRIPTION_LEN,
        IS_COMPLETE,
        RGB,
        known[at::DEVICE],
        8,
        CLIPS,
        1,
        16,
        LIGHTS,
        1,
        0,
    ];
    for _ in ["lines", "triangles"] {
        words.push(PRIMITIVES_LEN);
        words.extend(&known[at::PRIMITIVES..at::TEXTURE_FILTERS]);
        words.extend([
            known[at::TEXTURE_FILTERS] | OLD_FILTERS,
            BLENDS,
            known[at::TEXTURE_ADDRESSES],
            0,
            0,
        ]);
    }
    words.extend([DEPTHS, DEPTHS, 0, 0]);
    words.extend([0; 6]);
    words
}

pub(super) fn extended(known: &[u32], len: u32) -> Vec<u32> {
    let pair = |low: usize, high: usize| known[low] | known[high] << 16;
    let mut words = vec![
        len,
        1,
        known[at::TEXTURE_WIDTH],
        1,
        known[at::TEXTURE_HEIGHT],
        0,
        0,
        0,
        0,
        known[at::TEXTURE_REPEAT],
        known[at::TEXTURE_ASPECT],
        known[at::ANISOTROPY],
    ];
    words.extend(&known[at::BAND..=at::TEXTURE_OPERATIONS]);
    words.extend([
        pair(at::STAGES, at::TEXTURES),
        known[at::LIGHTS],
        known[at::GREATEST_W],
        pair(at::PLANES, at::MATRICES),
        known[at::VERTICES],
        0,
        0,
        0,
        0,
    ]);
    words
}

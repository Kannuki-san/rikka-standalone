//! VP9: `DXVA_PicParams_VP9`, and the structures of Vulkan for it, which the
//! bindings do not know yet.

use crate::bits::{Flags, Header};
use crate::picture::{self, Info, Picture, Reference, Request};
use crate::raw::{raw, read as read_raw};

raw! {
    PicParams {
        current: u8,
        profile: u8,
        format: u16,
        width: u32,
        height: u32,
        luma_depth: u8,
        chroma_depth: u8,
        filter: u8,
        reserved: u8,
        kept: [u8; 8],
        kept_widths: [u32; 8],
        kept_heights: [u32; 8],
        references: [u8; 3],
        sign_bias: [i8; 4],
        filter_level: u8,
        sharpness: u8,
        control: u8,
        reference_deltas: [i8; 4],
        mode_deltas: [i8; 2],
        base_index: i16,
        luma_delta: i8,
        chroma_dc_delta: i8,
        chroma_ac_delta: i8,
        segment_flags: u8,
        tree: [u8; 7],
        prediction: [u8; 3],
        features: [[i16; 4]; 8],
        feature_masks: [u8; 8],
        tile_columns: u8,
        tile_rows: u8,
        header_len: u16,
        compressed_len: u16,
    }
}

/// `StdVideoVP9ColorConfig`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct ColorConfig {
    pub flags: u32,
    pub bit_depth: u8,
    pub subsampling: [u8; 2],
    pub reserved: u8,
    pub color_space: u32,
}

/// `StdVideoVP9LoopFilter`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct LoopFilter {
    pub flags: u32,
    pub level: u8,
    pub sharpness: u8,
    pub updated_references: u8,
    pub reference_deltas: [i8; 4],
    pub updated_modes: u8,
    pub mode_deltas: [i8; 2],
}

/// `StdVideoVP9Segmentation`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Segmentation {
    pub flags: u32,
    pub tree: [u8; 7],
    pub prediction: [u8; 3],
    pub enabled: [u8; 8],
    pub data: [[i16; 4]; 8],
}

/// `StdVideoDecodeVP9PictureInfo`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct PictureInfo {
    pub flags: u32,
    pub profile: u32,
    pub frame_type: u32,
    pub context: u8,
    pub reset_context: u8,
    pub refreshed: u8,
    pub sign_bias: u8,
    pub filter: u32,
    pub base_index: u8,
    pub luma_delta: i8,
    pub chroma_dc_delta: i8,
    pub chroma_ac_delta: i8,
    pub tile_columns: u8,
    pub tile_rows: u8,
    pub reserved: [u16; 3],
    pub color: *const ColorConfig,
    pub loop_filter: *const LoopFilter,
    pub segmentation: *const Segmentation,
}

const _: () = assert!(size_of::<ColorConfig>() == 12);
const _: () = assert!(size_of::<LoopFilter>() == 16);
const _: () = assert!(size_of::<Segmentation>() == 88);
const _: () = assert!(size_of::<PictureInfo>() == 56);

/// Bits of [`PictureInfo::flags`].
pub mod flag {
    pub const ERROR_RESILIENT: u32 = 1;
    pub const INTRA_ONLY: u32 = 1 << 1;
    pub const PRECISE_VECTORS: u32 = 1 << 2;
    pub const REFRESHES_CONTEXT: u32 = 1 << 3;
    pub const PARALLEL: u32 = 1 << 4;
    pub const SEGMENTED: u32 = 1 << 5;
    pub const SHOWN: u32 = 1 << 6;
    pub const USES_LAST_VECTORS: u32 = 1 << 7;
}

/// What Vulkan wants to know of a picture of VP9.
#[derive(Clone, Copy, Debug)]
pub struct Parameters {
    pub info: PictureInfo,
    pub color: ColorConfig,
    pub loop_filter: LoopFilter,
    pub segmentation: Segmentation,
    /// The surfaces of the last, the golden and the alternative picture.
    pub names: [Option<u8>; 3],
    /// Where the compressed header and the tiles begin.
    pub offsets: [u32; 2],
}

const NOBODY: u8 = 0xff;
const MARK: u8 = 0x80;

fn refreshed(coded: &[u8]) -> Option<u8> {
    const SYNC_LEN: u32 = 24;
    const DEEPEST: u32 = 3;
    const RGB: u32 = 7;
    let mut header = Header::new(coded, false);
    header.take(2)?;
    let profile = header.bit()? | header.bit()? << 1;
    if profile == DEEPEST {
        header.bit()?;
    }
    let shows_known = header.bit()?;
    if shows_known != 0 {
        return Some(0);
    }
    let is_key = header.bit()? == 0;
    let is_shown = header.bit()?;
    let is_resilient = header.bit()?;
    if is_key {
        return Some(0xff);
    }
    let is_intra = is_shown == 0 && header.bit()? != 0;
    if is_resilient == 0 {
        header.take(2)?;
    }
    if is_intra {
        header.take(SYNC_LEN)?;
        if profile > 0 {
            if profile >= 2 {
                header.bit()?;
            }
            if header.take(3)? != RGB {
                header.bit()?;
                if profile & 1 != 0 {
                    header.take(3)?;
                }
            } else if profile & 1 != 0 {
                header.bit()?;
            }
        }
    }
    header.take(8).map(|flags| flags as u8)
}

pub(crate) fn read(request: Request<'_>) -> Option<Picture> {
    let given: PicParams = read_raw(request.parameters, size_of::<PicParams>())?;
    let mut format = Flags::new(given.format);
    let is_inter = format.next();
    let is_shown = format.next();
    let is_resilient = format.next();
    let subsampling = [format.next() as u8, format.next() as u8];
    let _extra_plane = format.next();
    let refreshes_context = format.next();
    let is_parallel = format.next();
    let is_intra_only = format.next();
    let context = format.take(2);
    let reset_context = format.take(2);
    let is_precise = format.next();
    let mut control = Flags::new(given.control);
    let has_deltas = control.next();
    let updates_deltas = control.next();
    let uses_last_vectors = control.next();
    let segment_flags = u32::from(given.segment_flags);
    if subsampling != [1, 1] {
        return None;
    }

    let mut flags = 0;
    for (is_set, bit) in [
        (is_resilient, flag::ERROR_RESILIENT),
        (is_intra_only, flag::INTRA_ONLY),
        (is_precise, flag::PRECISE_VECTORS),
        (refreshes_context, flag::REFRESHES_CONTEXT),
        (is_parallel, flag::PARALLEL),
        (segment_flags & 1, flag::SEGMENTED),
        (is_shown, flag::SHOWN),
        (uses_last_vectors, flag::USES_LAST_VECTORS),
    ] {
        flags |= is_set * bit;
    }
    let sign_bias = given.sign_bias;
    let sign_bias = (0..sign_bias.len())
        .filter(|name| sign_bias[*name] != 0)
        .fold(0, |mask, name| mask | 1 << name);
    let coded = request.bitstream.pieces.first().and_then(|(start, len)| {
        let start = *start as usize;
        request.bitstream.data.get(start..start + *len as usize)
    });
    let is_key = is_inter == 0;
    let refreshed = coded
        .and_then(refreshed)
        .unwrap_or(if is_key { 0xff } else { 0 });
    let info = PictureInfo {
        flags,
        profile: given.profile.into(),
        frame_type: is_inter,
        context: context as u8,
        reset_context: reset_context as u8,
        refreshed,
        sign_bias,
        filter: given.filter.into(),
        base_index: given.base_index as u8,
        luma_delta: given.luma_delta,
        chroma_dc_delta: given.chroma_dc_delta,
        chroma_ac_delta: given.chroma_ac_delta,
        tile_columns: given.tile_columns,
        tile_rows: given.tile_rows,
        reserved: [0; 3],
        color: std::ptr::null(),
        loop_filter: std::ptr::null(),
        segmentation: std::ptr::null(),
    };
    let surface_of = |entry: u8| (entry != NOBODY).then_some(entry & !MARK);
    let mut references: Vec<Reference> = Vec::new();
    for entry in given.kept.into_iter().chain(given.references) {
        let Some(surface) = surface_of(entry) else {
            continue;
        };
        if !references.iter().any(|known| known.surface == surface) {
            references.push(Reference {
                surface,
                info: Info::Vp9,
            });
        }
    }
    let is_predicted = !is_key && is_intra_only == 0;
    let names = given
        .references
        .map(|entry| surface_of(entry).filter(|_| is_predicted));
    let header_len = u32::from(given.header_len);
    Some(Picture {
        surface: given.current & !MARK,
        size: [given.width, given.height],
        references,
        info: Info::Vp9,
        parameters: picture::Parameters::Vp9(Box::new(Parameters {
            info,
            color: ColorConfig {
                bit_depth: given.luma_depth + 8,
                subsampling,
                ..ColorConfig::default()
            },
            loop_filter: LoopFilter {
                flags: has_deltas | updates_deltas << 1,
                level: given.filter_level,
                sharpness: given.sharpness,
                updated_references: 0xf,
                reference_deltas: given.reference_deltas,
                updated_modes: 0x3,
                mode_deltas: given.mode_deltas,
            },
            segmentation: Segmentation {
                flags: segmentation_flags(segment_flags),
                tree: given.tree,
                prediction: given.prediction,
                enabled: given.feature_masks,
                data: given.features,
            },
            names,
            offsets: [header_len, header_len + u32::from(given.compressed_len)],
        })),
    })
}

fn segmentation_flags(given: u32) -> u32 {
    let [is_enabled, updates_map, over_time, is_absolute] =
        [0, 1, 2, 3].map(|bit| given >> bit & 1);
    updates_map | over_time << 1 | is_enabled << 2 | is_absolute << 3
}

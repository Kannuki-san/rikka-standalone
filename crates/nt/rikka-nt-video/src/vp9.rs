//! VP9: `DXVA_PicParams_VP9` and what goes with it.

use rikka_vulkan::vk;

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

/// What Vulkan wants to know of a picture of VP9.
#[derive(Clone, Copy, Debug)]
pub struct Parameters {
    pub info: vk::DecodeVP9PictureInfo<'static>,
    pub color: vk::VP9ColorConfig,
    pub loop_filter: vk::VP9LoopFilter,
    pub segmentation: vk::VP9Segmentation,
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
    let subsampling = [format.next(), format.next()].map(u8::from);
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
    if subsampling != [1, 1] {
        return None;
    }

    let flags = vk::DecodeVP9PictureInfoFlags::default()
        .error_resilient_mode(is_resilient)
        .intra_only(is_intra_only)
        .allow_high_precision_mv(is_precise)
        .refresh_frame_context(refreshes_context)
        .frame_parallel_decoding_mode(is_parallel)
        .segmentation_enabled(given.segment_flags & 1 != 0)
        .show_frame(is_shown)
        .use_prev_frame_mvs(uses_last_vectors);
    let sign_bias = given.sign_bias;
    let sign_bias = (0..sign_bias.len())
        .filter(|name| sign_bias[*name] != 0)
        .fold(0, |mask, name| mask | 1 << name);
    let coded = request.bitstream.pieces.first().and_then(|(start, len)| {
        let start = *start as usize;
        request.bitstream.data.get(start..start + *len as usize)
    });
    let is_key = !is_inter;
    let refreshed = coded
        .and_then(refreshed)
        .unwrap_or(if is_key { 0xff } else { 0 });
    let info = vk::DecodeVP9PictureInfo {
        flags,
        profile: vk::VP9Profile::from_raw(given.profile.into()),
        frame_type: vk::VP9FrameType::from_raw(is_inter.into()),
        frame_context_idx: context as u8,
        reset_frame_context: reset_context as u8,
        refresh_frame_flags: refreshed,
        ref_frame_sign_bias_mask: sign_bias,
        interpolation_filter: vk::VP9InterpolationFilter::from_raw(given.filter.into()),
        base_q_idx: given.base_index as u8,
        delta_q_y_dc: given.luma_delta,
        delta_q_uv_dc: given.chroma_dc_delta,
        delta_q_uv_ac: given.chroma_ac_delta,
        tile_cols_log2: given.tile_columns,
        tile_rows_log2: given.tile_rows,
        ..Default::default()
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
    let is_predicted = !is_key && !is_intra_only;
    let names = given
        .references
        .map(|entry| surface_of(entry).filter(|_| is_predicted));
    let mut color = vk::VP9ColorConfig {
        bit_depth: given.luma_depth + 8,
        ..Default::default()
    };
    [color.subsampling_x, color.subsampling_y] = subsampling;
    let loop_filter = vk::VP9LoopFilter {
        flags: vk::VP9LoopFilterFlags::default()
            .loop_filter_delta_enabled(has_deltas)
            .loop_filter_delta_update(updates_deltas),
        loop_filter_level: given.filter_level,
        loop_filter_sharpness: given.sharpness,
        update_ref_delta: 0xf,
        loop_filter_ref_deltas: given.reference_deltas,
        update_mode_delta: 0x3,
        loop_filter_mode_deltas: given.mode_deltas,
    };
    let header_len = u32::from(given.header_len);
    Some(Picture {
        surface: given.current & !MARK,
        size: [given.width, given.height],
        references,
        info: Info::Vp9,
        parameters: picture::Parameters::Vp9(Box::new(Parameters {
            info,
            color,
            loop_filter,
            segmentation: segmentation(&given),
            names,
            offsets: [header_len, header_len + u32::from(given.compressed_len)],
        })),
    })
}

fn segmentation(given: &PicParams) -> vk::VP9Segmentation {
    let [is_enabled, updates_map, over_time, is_absolute] =
        [0, 1, 2, 3].map(|bit| given.segment_flags >> bit & 1 != 0);
    vk::VP9Segmentation {
        flags: vk::VP9SegmentationFlags::default()
            .segmentation_update_map(updates_map)
            .segmentation_temporal_update(over_time)
            .segmentation_update_data(is_enabled)
            .segmentation_abs_or_delta_update(is_absolute),
        segmentation_tree_probs: given.tree,
        segmentation_pred_prob: given.prediction,
        feature_enabled: given.feature_masks,
        feature_data: given.features,
    }
}

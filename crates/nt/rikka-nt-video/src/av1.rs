//! AV1: `DXVA_PicParams_AV1` and what goes with it.

use ash::vk::native::{
    StdVideoAV1CDEF, StdVideoAV1ColorConfig, StdVideoAV1FilmGrain, StdVideoAV1GlobalMotion,
    StdVideoAV1LoopFilter, StdVideoAV1LoopRestoration, StdVideoAV1Quantization,
    StdVideoAV1Segmentation, StdVideoAV1SequenceHeader, StdVideoAV1TileInfo,
    StdVideoDecodeAV1PictureInfo, StdVideoDecodeAV1ReferenceInfo,
};

use crate::bits::Flags;
use crate::picture::{self, Blank as _, Info, Known, Picture, Reference, Request, blank};
use crate::raw::{raw, read as read_raw};

blank!(
    StdVideoAV1CDEF,
    StdVideoAV1ColorConfig,
    StdVideoAV1FilmGrain,
    StdVideoAV1GlobalMotion,
    StdVideoAV1LoopFilter,
    StdVideoAV1LoopRestoration,
    StdVideoAV1Quantization,
    StdVideoAV1Segmentation,
    StdVideoAV1SequenceHeader,
    StdVideoAV1TileInfo,
    StdVideoDecodeAV1PictureInfo,
    StdVideoDecodeAV1ReferenceInfo,
);

const NAMES: usize = 7;
const KEPT: usize = 8;
const MOST_TILES: usize = 64;

raw! {
    Entry {
        width: u32,
        height: u32,
        motion: [i32; 6],
        motion_flags: u8,
        index: u8,
        reserved: u16,
    }
    PicParams {
        width: u32,
        height: u32,
        most_width: u32,
        most_height: u32,
        current: u8,
        scale: u8,
        depth: u8,
        profile: u8,
        columns: u8,
        rows: u8,
        context_tile: u16,
        widths: [u16; MOST_TILES],
        heights: [u16; MOST_TILES],
        tools: u32,
        format: u8,
        primary: u8,
        order: u8,
        order_len: u8,
        references: [Entry; NAMES],
        kept: [u8; KEPT],
        levels: [u8; 4],
        sharpness: u8,
        filter_flags: u8,
        reference_deltas: [i8; 8],
        mode_deltas: [i8; 2],
        filter_delta_scale: u8,
        restoration: [u8; 3],
        restoration_len: [u16; 3],
        filter_reserved: u16,
        quantization_flags: u8,
        base_index: u8,
        luma_dc: i8,
        blue_dc: i8,
        red_dc: i8,
        blue_ac: i8,
        red_ac: i8,
        matrices: [u8; 3],
        quantization_reserved: u16,
        direction_flags: u8,
        luma_strengths: [u8; 8],
        chroma_strengths: [u8; 8],
        filter: u8,
        segment_flags: u8,
        segment_reserved: [u8; 3],
        feature_masks: [u8; 8],
        features: [[i16; 8]; 8],
        grain_flags: u16,
        grain_seed: u16,
        luma_points: [[u8; 2]; 14],
        luma_point_count: u8,
        blue_points: [[u8; 2]; 10],
        blue_point_count: u8,
        red_points: [[u8; 2]; 10],
        red_point_count: u8,
        luma_coefficients: [u8; 24],
        blue_coefficients: [u8; 25],
        red_coefficients: [u8; 25],
        blue_factors: [u8; 2],
        red_factors: [u8; 2],
        grain_reserved: u8,
        blue_offset: i16,
        red_offset: i16,
    }
}

/// How a picture is divided, in the numbers Vulkan wants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tiles {
    pub column_starts: Vec<u16>,
    pub row_starts: Vec<u16>,
    pub widths: Vec<u16>,
    pub heights: Vec<u16>,
}

/// What Vulkan wants to know of a picture of AV1.
#[derive(Clone, Debug)]
pub struct Parameters {
    pub sequence: StdVideoAV1SequenceHeader,
    pub color: StdVideoAV1ColorConfig,
    pub info: StdVideoDecodeAV1PictureInfo,
    pub tile_info: StdVideoAV1TileInfo,
    pub tiles: Tiles,
    pub quantization: StdVideoAV1Quantization,
    pub segmentation: StdVideoAV1Segmentation,
    pub loop_filter: StdVideoAV1LoopFilter,
    pub directions: StdVideoAV1CDEF,
    pub restoration: StdVideoAV1LoopRestoration,
    pub motion: StdVideoAV1GlobalMotion,
    /// Nothing for a picture shown as it is.
    pub grain: Option<StdVideoAV1FilmGrain>,
    /// The surfaces of the pictures it refers to by their names.
    pub names: [Option<u8>; NAMES],
}

const NOBODY: u8 = 0xff;

fn starts(sizes: &[u16], unit: u16, end: u16) -> Vec<u16> {
    let mut at = 0;
    let mut starts = Vec::with_capacity(sizes.len() + 1);
    for size in sizes {
        starts.push(at);
        at += size * unit;
    }
    starts.push(end);
    starts
}

impl Tiles {
    fn new(given: &PicParams, unit: u16) -> Self {
        let (widths, heights) = (given.widths, given.heights);
        let columns = usize::from(given.columns).min(MOST_TILES);
        let rows = usize::from(given.rows).min(MOST_TILES);
        let small_blocks = |side: u32| (side.div_ceil(8) * 2) as u16;
        let coded_width = scaled(given.width, given.scale);
        let less_one = |sizes: &[u16]| sizes.iter().map(|size| size.saturating_sub(1)).collect();
        Self {
            column_starts: starts(&widths[..columns], unit, small_blocks(coded_width)),
            row_starts: starts(&heights[..rows], unit, small_blocks(given.height)),
            widths: less_one(&widths[..columns]),
            heights: less_one(&heights[..rows]),
        }
    }
}

const UNSCALED: u8 = 8;

fn scaled(width: u32, scale: u8) -> u32 {
    let scale = u32::from(scale.max(UNSCALED));
    (width * u32::from(UNSCALED) + scale / 2) / scale
}

fn distance(from: u8, to: u8, len: u8) -> i32 {
    if len == 0 {
        return 0;
    }
    let half = 1 << (len - 1);
    let difference = i32::from(from) - i32::from(to);
    (difference & (half - 1)) - (difference & half)
}

fn skip_names(orders: &[u8; KEPT], order: u8, len: u8) -> [u8; 2] {
    let mut forward: Option<(usize, u8)> = None;
    let mut backward: Option<(usize, u8)> = None;
    for (name, one) in orders.iter().copied().enumerate().skip(1) {
        let from_here = distance(one, order, len);
        if from_here < 0 {
            if forward.is_none_or(|(_, best)| distance(one, best, len) > 0) {
                forward = Some((name, one));
            }
        } else if from_here > 0 && backward.is_none_or(|(_, best)| distance(one, best, len) < 0) {
            backward = Some((name, one));
        }
    }
    let Some((forward, before)) = forward else {
        return [0; 2];
    };
    let second = backward.map(|(name, _)| name).or_else(|| {
        let mut second: Option<(usize, u8)> = None;
        for (name, one) in orders.iter().copied().enumerate().skip(1) {
            if distance(one, before, len) < 0
                && second.is_none_or(|(_, best)| distance(one, best, len) > 0)
            {
                second = Some((name, one));
            }
        }
        second.map(|(name, _)| name)
    });
    second.map_or([0; 2], |second| {
        [forward.min(second) as u8, forward.max(second) as u8]
    })
}

fn grain(given: &PicParams) -> Option<StdVideoAV1FilmGrain> {
    let mut flags = Flags::new(given.grain_flags);
    if flags.next() == 0 {
        return None;
    }
    let mut grain = StdVideoAV1FilmGrain::blank();
    grain.grain_scaling_minus_8 = flags.take(2) as u8;
    grain.flags.set_chroma_scaling_from_luma(flags.next());
    grain.ar_coeff_lag = flags.take(2) as u8;
    grain.ar_coeff_shift_minus_6 = flags.take(2) as u8;
    grain.grain_scale_shift = flags.take(2) as u8;
    grain.flags.set_overlap_flag(flags.next());
    grain.flags.set_clip_to_restricted_range(flags.next());
    grain.flags.set_update_grain(1);
    grain.grain_seed = given.grain_seed;
    grain.num_y_points = given.luma_point_count.min(14);
    grain.num_cb_points = given.blue_point_count.min(10);
    grain.num_cr_points = given.red_point_count.min(10);
    grain.point_y_value = given.luma_points.map(|point| point[0]);
    grain.point_y_scaling = given.luma_points.map(|point| point[1]);
    grain.point_cb_value = given.blue_points.map(|point| point[0]);
    grain.point_cb_scaling = given.blue_points.map(|point| point[1]);
    grain.point_cr_value = given.red_points.map(|point| point[0]);
    grain.point_cr_scaling = given.red_points.map(|point| point[1]);
    grain.ar_coeffs_y_plus_128 = given.luma_coefficients.map(u8::cast_signed);
    grain.ar_coeffs_cb_plus_128 = given.blue_coefficients.map(u8::cast_signed);
    grain.ar_coeffs_cr_plus_128 = given.red_coefficients.map(u8::cast_signed);
    [grain.cb_mult, grain.cb_luma_mult] = given.blue_factors;
    [grain.cr_mult, grain.cr_luma_mult] = given.red_factors;
    grain.cb_offset = given.blue_offset as u16;
    grain.cr_offset = given.red_offset as u16;
    Some(grain)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn read(request: Request<'_>, known: Known<'_>) -> Option<Picture> {
    let given: PicParams = read_raw(request.parameters, size_of::<PicParams>())?;
    let mut format = Flags::new(given.format);
    let kind = format.take(2);
    let _is_shown = format.next();
    let _can_be_shown = format.next();
    let subsampling = [format.next() as u8, format.next() as u8];
    let is_gray = format.next();
    if given.profile != 0 || is_gray == 0 && subsampling != [1, 1] {
        return None;
    }

    let mut tools = Flags::new(given.tools);
    let mut sequence = StdVideoAV1SequenceHeader::blank();
    let mut info = StdVideoDecodeAV1PictureInfo::blank();
    let has_large_blocks = tools.next();
    let set = &mut sequence.flags;
    set.set_use_128x128_superblock(has_large_blocks);
    set.set_enable_intra_edge_filter(tools.next());
    set.set_enable_interintra_compound(tools.next());
    set.set_enable_masked_compound(tools.next());
    let warps = tools.next();
    set.set_enable_warped_motion(warps);
    set.set_enable_dual_filter(tools.next());
    set.set_enable_jnt_comp(tools.next());
    let is_screen = tools.next();
    let has_whole_vectors = tools.next();
    set.set_enable_cdef(tools.next());
    set.set_enable_restoration(tools.next());
    let has_grain = tools.next();
    set.set_film_grain_params_present(has_grain);
    let copies_within = tools.next();
    let is_precise = tools.next();
    let switches_motion = tools.next();
    set.set_enable_filter_intra(tools.next());
    let keeps_statistics = tools.next();
    let has_fixed_statistics = tools.next();
    let chooses_references = tools.next();
    let has_skip_mode = tools.next();
    let has_few_transforms = tools.next();
    let is_scaled = tools.next();
    set.set_enable_superres(is_scaled);
    let transform_mode = tools.take(2);
    let uses_kept_vectors = tools.next();
    set.set_enable_ref_frame_mvs(tools.next());
    let is_kept = tools.next();
    set.set_enable_order_hint(u32::from(given.order_len > 0));
    sequence.frame_width_bits_minus_1 = 15;
    sequence.frame_height_bits_minus_1 = 15;
    sequence.max_frame_width_minus_1 = given.most_width.max(given.width).saturating_sub(1) as u16;
    sequence.max_frame_height_minus_1 =
        given.most_height.max(given.height).saturating_sub(1) as u16;
    sequence.order_hint_bits_minus_1 = given.order_len.saturating_sub(1);
    sequence.seq_force_integer_mv = 2;
    sequence.seq_force_screen_content_tools = 2;

    let has_split_chroma = given.blue_dc != given.red_dc || given.blue_ac != given.red_ac;
    let mut color = StdVideoAV1ColorConfig::blank();
    color.flags.set_mono_chrome(is_gray);
    color.flags.set_separate_uv_delta_q(has_split_chroma.into());
    color.BitDepth = given.depth;
    [color.subsampling_x, color.subsampling_y] = subsampling;
    color.color_primaries = 2;
    color.transfer_characteristics = 2;
    color.matrix_coefficients = 2;

    let entries = given.references;
    let kept = given.kept;
    let is_inter = matches!(kind, 1 | 3);
    let names: [Option<u8>; NAMES] = std::array::from_fn(|name| {
        let index = usize::from(entries[name].index);
        let surface = kept.get(index).copied().filter(|_| is_inter);
        surface.filter(|surface| *surface != NOBODY)
    });
    let known_info = |surface: u8| match known(surface) {
        Some(Info::Av1(info)) => Some(info),
        _ => None,
    };
    let mut orders = [0; KEPT];
    for (name, surface) in names.iter().enumerate() {
        let known = surface.and_then(known_info);
        orders[name + 1] = known.map_or(0, |known| known.OrderHint);
    }

    let mut filter_flags = Flags::new(given.filter_flags);
    let has_deltas = filter_flags.next();
    let updates_deltas = filter_flags.next();
    let has_many_filter_deltas = filter_flags.next();
    let has_filter_deltas = filter_flags.next();
    let mut quantization_flags = Flags::new(given.quantization_flags);
    let has_quantizer_deltas = quantization_flags.next();
    let quantizer_delta_scale = quantization_flags.take(2);
    let mut segment_flags = Flags::new(given.segment_flags);
    let restoration = given.restoration;
    let set = &mut info.flags;
    set.set_disable_cdf_update(has_fixed_statistics);
    set.set_use_superres(u32::from(is_scaled != 0 && given.scale > UNSCALED));
    set.set_allow_screen_content_tools(is_screen);
    set.set_is_filter_switchable(u32::from(given.filter == 4));
    set.set_force_integer_mv(has_whole_vectors);
    set.set_allow_intrabc(copies_within);
    set.set_allow_high_precision_mv(is_precise);
    set.set_is_motion_mode_switchable(switches_motion);
    set.set_use_ref_frame_mvs(uses_kept_vectors);
    set.set_disable_frame_end_update_cdf(keeps_statistics);
    set.set_allow_warped_motion(warps);
    set.set_reduced_tx_set(has_few_transforms);
    set.set_reference_select(chooses_references);
    set.set_skip_mode_present(has_skip_mode);
    set.set_delta_q_present(has_quantizer_deltas);
    set.set_delta_lf_present(has_filter_deltas);
    set.set_delta_lf_multi(has_many_filter_deltas);
    let is_segmented = segment_flags.next();
    set.set_segmentation_enabled(is_segmented);
    set.set_segmentation_update_map(segment_flags.next());
    set.set_segmentation_update_data(segment_flags.next());
    set.set_segmentation_temporal_update(segment_flags.next());
    set.set_UsesLr(restoration.iter().any(|kind| *kind != 0).into());
    set.set_usesChromaLr(restoration[1..].iter().any(|kind| *kind != 0).into());
    let grain = grain(&given);
    set.set_apply_grain(grain.is_some().into());
    info.frame_type = kind;
    info.OrderHint = given.order;
    info.primary_ref_frame = given.primary;
    info.refresh_frame_flags = if kind == 0 || is_kept != 0 { 0xff } else { 0 };
    info.interpolation_filter = given.filter.into();
    info.TxMode = transform_mode;
    info.delta_q_res = quantizer_delta_scale as u8;
    info.delta_lf_res = given.filter_delta_scale;
    if has_skip_mode != 0 {
        info.SkipModeFrame = skip_names(&orders, given.order, given.order_len);
    }
    info.coded_denom = given.scale.saturating_sub(UNSCALED + 1);
    info.OrderHints = orders;

    let mut tile_info = StdVideoAV1TileInfo::blank();
    tile_info.TileCols = given.columns;
    tile_info.TileRows = given.rows;
    tile_info.context_update_tile_id = given.context_tile;
    tile_info.tile_size_bytes_minus_1 = 3;

    let mut quantization = StdVideoAV1Quantization::blank();
    let [luma_matrix, blue_matrix, red_matrix] = given.matrices;
    quantization
        .flags
        .set_using_qmatrix(u32::from(luma_matrix != NOBODY));
    quantization
        .flags
        .set_diff_uv_delta(has_split_chroma.into());
    quantization.base_q_idx = given.base_index;
    quantization.DeltaQYDc = given.luma_dc;
    quantization.DeltaQUDc = given.blue_dc;
    quantization.DeltaQUAc = given.blue_ac;
    quantization.DeltaQVDc = given.red_dc;
    quantization.DeltaQVAc = given.red_ac;
    if luma_matrix != NOBODY {
        quantization.qm_y = luma_matrix;
        quantization.qm_u = blue_matrix;
        quantization.qm_v = red_matrix;
    }

    let mut segmentation = StdVideoAV1Segmentation::blank();
    if is_segmented != 0 {
        segmentation.FeatureEnabled = given.feature_masks;
        segmentation.FeatureData = given.features;
    }

    let mut loop_filter = StdVideoAV1LoopFilter::blank();
    loop_filter.flags.set_loop_filter_delta_enabled(has_deltas);
    loop_filter
        .flags
        .set_loop_filter_delta_update(updates_deltas);
    loop_filter.loop_filter_level = given.levels;
    loop_filter.loop_filter_sharpness = given.sharpness;
    loop_filter.update_ref_delta = 0xff;
    loop_filter.loop_filter_ref_deltas = given.reference_deltas;
    loop_filter.update_mode_delta = 0x3;
    loop_filter.loop_filter_mode_deltas = given.mode_deltas;

    let mut directions = StdVideoAV1CDEF::blank();
    let mut direction_flags = Flags::new(given.direction_flags);
    directions.cdef_damping_minus_3 = direction_flags.take(2) as u8;
    directions.cdef_bits = direction_flags.take(2) as u8;
    directions.cdef_y_pri_strength = given.luma_strengths.map(|strength| strength & 0x3f);
    directions.cdef_y_sec_strength = given.luma_strengths.map(|strength| strength >> 6);
    directions.cdef_uv_pri_strength = given.chroma_strengths.map(|strength| strength & 0x3f);
    directions.cdef_uv_sec_strength = given.chroma_strengths.map(|strength| strength >> 6);

    let mut restored = StdVideoAV1LoopRestoration::blank();
    const LEAST_UNIT: u16 = 5;
    restored.FrameRestorationType = restoration.map(u32::from);
    restored.LoopRestorationSize =
        { given.restoration_len }.map(|len| len.saturating_sub(LEAST_UNIT));

    let mut motion = StdVideoAV1GlobalMotion::blank();
    motion.gm_params = [[0, 0, 1 << 16, 0, 0, 1 << 16]; KEPT];
    for (name, entry) in entries.iter().enumerate() {
        if is_inter {
            motion.GmType[name + 1] = entry.motion_flags >> 1 & 0x3;
            motion.gm_params[name + 1] = entry.motion;
        }
    }

    let mut own = StdVideoDecodeAV1ReferenceInfo::blank();
    own.flags.set_disable_frame_end_update_cdf(keeps_statistics);
    own.flags.set_segmentation_enabled(is_segmented);
    own.frame_type = kind as u8;
    own.OrderHint = given.order;
    own.SavedOrderHints = orders;
    own.RefFrameSignBias = (1..KEPT)
        .filter(|name| distance(orders[*name], given.order, given.order_len) > 0)
        .fold(0, |mask, name| mask | 1 << name);

    let mut references: Vec<Reference> = Vec::new();
    for surface in kept.into_iter().filter(|surface| *surface != NOBODY) {
        let is_listed = references.iter().any(|one| one.surface == surface);
        if let Some(info) = known_info(surface).filter(|_| !is_listed) {
            references.push(Reference {
                surface,
                info: Info::Av1(info),
            });
        }
    }
    let unit = if has_large_blocks != 0 { 32 } else { 16 };
    Some(Picture {
        surface: given.current,
        size: [given.width, given.height],
        references,
        info: Info::Av1(own),
        parameters: picture::Parameters::Av1(Box::new(Parameters {
            sequence,
            color,
            info,
            tile_info,
            tiles: Tiles::new(&given, unit),
            quantization,
            segmentation,
            loop_filter,
            directions,
            restoration: restored,
            motion,
            grain,
            names,
        })),
    })
}

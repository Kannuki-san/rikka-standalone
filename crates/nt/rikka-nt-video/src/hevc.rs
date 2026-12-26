//! HEVC: `DXVA_PicParams_HEVC` and what goes with it.

use ash::vk::native::{
    StdVideoDecodeH265PictureInfo, StdVideoDecodeH265ReferenceInfo,
    StdVideoH265ChromaFormatIdc_STD_VIDEO_H265_CHROMA_FORMAT_IDC_420 as CHROMA_420,
    StdVideoH265DecPicBufMgr, StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_6_2 as LEVEL,
    StdVideoH265PictureParameterSet,
    StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN as MAIN,
    StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN_10 as MAIN_10,
    StdVideoH265ProfileTierLevel, StdVideoH265ScalingLists, StdVideoH265SequenceParameterSet,
    StdVideoH265ShortTermRefPicSet, StdVideoH265VideoParameterSet,
};

use crate::bits::Flags;
use crate::picture::{self, Blank as _, Info, Picture, Reference, Request, blank};
use crate::raw::{raw, read as read_raw};

blank!(
    StdVideoDecodeH265PictureInfo,
    StdVideoDecodeH265ReferenceInfo,
    StdVideoH265DecPicBufMgr,
    StdVideoH265PictureParameterSet,
    StdVideoH265ProfileTierLevel,
    StdVideoH265ScalingLists,
    StdVideoH265SequenceParameterSet,
    StdVideoH265ShortTermRefPicSet,
    StdVideoH265VideoParameterSet,
);

raw! {
    PicParams {
        width: u16,
        height: u16,
        format: u16,
        current: u8,
        most_kept: u8,
        least_block: u8,
        block_range: u8,
        least_transform: u8,
        transform_range: u8,
        depth_between: u8,
        depth_within: u8,
        short_sets: u8,
        long_references: u8,
        first_active: u8,
        second_active: u8,
        init_qp: i8,
        set_deltas: u8,
        set_bits: u16,
        reserved: u16,
        tools: u32,
        settings: u32,
        blue_offset: i8,
        red_offset: i8,
        tile_columns: u8,
        tile_rows: u8,
        column_widths: [u16; 19],
        row_heights: [u16; 21],
        delta_depth: u8,
        beta_offset: i8,
        tc_offset: i8,
        merge_level: u8,
        order: i32,
        references: [u8; 15],
        more_reserved: u8,
        orders: [i32; 15],
        before: [u8; 8],
        after: [u8; 8],
        long: [u8; 8],
    }
    Matrices {
        smallest: [[u8; 16]; 6],
        small: [[u8; 64]; 6],
        large: [[u8; 64]; 6],
        largest: [[u8; 64]; 2],
        large_starts: [u8; 6],
        largest_starts: [u8; 2],
    }
}

const MOST_SETS: usize = 64;

/// What Vulkan wants to know of a picture of HEVC.
#[derive(Clone, Copy, Debug)]
pub struct Parameters {
    pub video: StdVideoH265VideoParameterSet,
    pub sequence: StdVideoH265SequenceParameterSet,
    pub picture: StdVideoH265PictureParameterSet,
    pub level: StdVideoH265ProfileTierLevel,
    pub kept: StdVideoH265DecPicBufMgr,
    /// Nothing without lists of its own.
    pub matrices: Option<StdVideoH265ScalingLists>,
    /// Slices name these only by their number.
    pub sets: [StdVideoH265ShortTermRefPicSet; MOST_SETS],
    pub info: StdVideoDecodeH265PictureInfo,
    /// The surfaces the lists of `info` stand for, in the same order.
    pub before: [Option<u8>; 8],
    pub after: [Option<u8>; 8],
    pub long: [Option<u8>; 8],
}

const NOBODY: u8 = 0xff;
const MARK: u8 = 0x80;

fn matrices(given: &[u8]) -> Option<StdVideoH265ScalingLists> {
    let given: Matrices = read_raw(given, size_of::<Matrices>())?;
    let mut lists = StdVideoH265ScalingLists::blank();
    lists.ScalingList4x4 = given.smallest;
    lists.ScalingList8x8 = given.small;
    lists.ScalingList16x16 = given.large;
    lists.ScalingList32x32 = given.largest;
    lists.ScalingListDCCoef16x16 = given.large_starts;
    lists.ScalingListDCCoef32x32 = given.largest_starts;
    Some(lists)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn read(request: Request<'_>) -> Option<Picture> {
    let given: PicParams = read_raw(request.parameters, size_of::<PicParams>())?;
    let mut format = Flags::new(given.format);
    let chroma = format.take(2);
    let has_separate_planes = format.next();
    let luma_depth = format.take(3);
    let chroma_depth = format.take(3);
    let order_len = format.take(4);
    if chroma != CHROMA_420 || has_separate_planes != 0 {
        return None;
    }
    let block = 1 << (u32::from(given.least_block) + 3);
    let size = [given.width, given.height].map(|side| u32::from(side) * block);

    let mut tools = Flags::new(given.tools);
    let mut sequence = StdVideoH265SequenceParameterSet::blank();
    let has_matrices = tools.next();
    let set = &mut sequence.flags;
    set.set_scaling_list_enabled_flag(has_matrices);
    set.set_amp_enabled_flag(tools.next());
    set.set_sample_adaptive_offset_enabled_flag(tools.next());
    set.set_pcm_enabled_flag(tools.next());
    sequence.pcm_sample_bit_depth_luma_minus1 = tools.take(4) as u8;
    sequence.pcm_sample_bit_depth_chroma_minus1 = tools.take(4) as u8;
    sequence.log2_min_pcm_luma_coding_block_size_minus3 = tools.take(2) as u8;
    sequence.log2_diff_max_min_pcm_luma_coding_block_size = tools.take(2) as u8;
    let set = &mut sequence.flags;
    set.set_pcm_loop_filter_disabled_flag(tools.next());
    set.set_long_term_ref_pics_present_flag(tools.next());
    set.set_sps_temporal_mvp_enabled_flag(tools.next());
    set.set_strong_intra_smoothing_enabled_flag(tools.next());
    let has_dependent_slices = tools.next();
    let says_output = tools.next();
    let extra_bits = tools.take(3);
    let hides_signs = tools.next();
    let has_cabac_choice = tools.next();
    sequence.chroma_format_idc = chroma;
    sequence.pic_width_in_luma_samples = size[0];
    sequence.pic_height_in_luma_samples = size[1];
    sequence.bit_depth_luma_minus8 = luma_depth as u8;
    sequence.bit_depth_chroma_minus8 = chroma_depth as u8;
    sequence.log2_max_pic_order_cnt_lsb_minus4 = order_len as u8;
    sequence.log2_min_luma_coding_block_size_minus3 = given.least_block;
    sequence.log2_diff_max_min_luma_coding_block_size = given.block_range;
    sequence.log2_min_luma_transform_block_size_minus2 = given.least_transform;
    sequence.log2_diff_max_min_luma_transform_block_size = given.transform_range;
    sequence.max_transform_hierarchy_depth_inter = given.depth_between;
    sequence.max_transform_hierarchy_depth_intra = given.depth_within;
    sequence.num_short_term_ref_pic_sets = given.short_sets.min(MOST_SETS as u8);
    sequence.num_long_term_ref_pics_sps = given.long_references;

    let mut settings = Flags::new(given.settings);
    let mut parameters = StdVideoH265PictureParameterSet::blank();
    let set = &mut parameters.flags;
    set.set_dependent_slice_segments_enabled_flag(has_dependent_slices);
    set.set_output_flag_present_flag(says_output);
    set.set_sign_data_hiding_enabled_flag(hides_signs);
    set.set_cabac_init_present_flag(has_cabac_choice);
    set.set_constrained_intra_pred_flag(settings.next());
    set.set_transform_skip_enabled_flag(settings.next());
    set.set_cu_qp_delta_enabled_flag(settings.next());
    set.set_pps_slice_chroma_qp_offsets_present_flag(settings.next());
    set.set_weighted_pred_flag(settings.next());
    set.set_weighted_bipred_flag(settings.next());
    set.set_transquant_bypass_enabled_flag(settings.next());
    let has_tiles = settings.next();
    set.set_tiles_enabled_flag(has_tiles);
    set.set_entropy_coding_sync_enabled_flag(settings.next());
    set.set_uniform_spacing_flag(settings.next());
    set.set_loop_filter_across_tiles_enabled_flag(settings.next());
    set.set_pps_loop_filter_across_slices_enabled_flag(settings.next());
    let overrides_deblocking = settings.next();
    let has_no_deblocking = settings.next();
    let controls_deblocking = overrides_deblocking != 0
        || has_no_deblocking != 0
        || given.beta_offset != 0
        || given.tc_offset != 0;
    set.set_deblocking_filter_control_present_flag(controls_deblocking.into());
    set.set_deblocking_filter_override_enabled_flag(overrides_deblocking);
    set.set_pps_deblocking_filter_disabled_flag(has_no_deblocking);
    set.set_lists_modification_present_flag(settings.next());
    set.set_slice_segment_header_extension_present_flag(settings.next());
    let is_entry = settings.next();
    let is_new_sequence = settings.next();
    parameters.num_extra_slice_header_bits = extra_bits as u8;
    parameters.num_ref_idx_l0_default_active_minus1 = given.first_active;
    parameters.num_ref_idx_l1_default_active_minus1 = given.second_active;
    parameters.init_qp_minus26 = given.init_qp;
    parameters.diff_cu_qp_delta_depth = given.delta_depth;
    parameters.pps_cb_qp_offset = given.blue_offset;
    parameters.pps_cr_qp_offset = given.red_offset;
    parameters.pps_beta_offset_div2 = given.beta_offset;
    parameters.pps_tc_offset_div2 = given.tc_offset;
    parameters.log2_parallel_merge_level_minus2 = given.merge_level;
    if has_tiles != 0 {
        parameters.num_tile_columns_minus1 = given.tile_columns;
        parameters.num_tile_rows_minus1 = given.tile_rows;
        parameters.column_width_minus1 = given.column_widths;
        parameters.row_height_minus1 = given.row_heights;
    }
    let matrices = request
        .matrices
        .filter(|_| has_matrices != 0)
        .and_then(matrices);
    parameters
        .flags
        .set_pps_scaling_list_data_present_flag(matrices.is_some().into());

    let mut level = StdVideoH265ProfileTierLevel::blank();
    level.general_profile_idc = if luma_depth.max(chroma_depth) > 0 {
        MAIN_10
    } else {
        MAIN
    };
    level.general_level_idc = LEVEL;
    let mut kept = StdVideoH265DecPicBufMgr::blank();
    kept.max_dec_pic_buffering_minus1 = [given.most_kept; 7];

    let entries = given.references;
    let orders = given.orders;
    let references = (0..entries.len())
        .filter(|index| entries[*index] != NOBODY)
        .map(|index| {
            let mut info = StdVideoDecodeH265ReferenceInfo::blank();
            info.flags
                .set_used_for_long_term_reference(u32::from(entries[index] & MARK != 0));
            info.PicOrderCntVal = orders[index];
            Reference {
                surface: entries[index] & !MARK,
                info: Info::Hevc(info),
            }
        })
        .collect();
    let on_surface = |indices: [u8; 8]| {
        indices.map(|index| {
            let entry = entries.get(usize::from(index)).copied();
            entry
                .filter(|entry| *entry != NOBODY)
                .map(|entry| entry & !MARK)
        })
    };

    let mut info = StdVideoDecodeH265PictureInfo::blank();
    info.flags.set_IrapPicFlag(is_entry);
    info.flags.set_IdrPicFlag(is_new_sequence);
    info.flags.set_IsReference(1);
    info.flags
        .set_short_term_ref_pic_set_sps_flag(u32::from(given.set_bits == 0));
    info.NumDeltaPocsOfRefRpsIdx = given.set_deltas;
    info.PicOrderCntVal = given.order;
    info.NumBitsForSTRefPicSetInSlice = given.set_bits;
    let mut own = StdVideoDecodeH265ReferenceInfo::blank();
    own.PicOrderCntVal = given.order;
    Some(Picture {
        surface: given.current & !MARK,
        size,
        references,
        info: Info::Hevc(own),
        parameters: picture::Parameters::Hevc(Box::new(Parameters {
            video: StdVideoH265VideoParameterSet::blank(),
            sequence,
            picture: parameters,
            level,
            kept,
            matrices,
            sets: [StdVideoH265ShortTermRefPicSet::blank(); MOST_SETS],
            info,
            before: on_surface(given.before),
            after: on_surface(given.after),
            long: on_surface(given.long),
        })),
    })
}

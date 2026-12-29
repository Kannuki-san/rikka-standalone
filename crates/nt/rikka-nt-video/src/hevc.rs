//! HEVC: `DXVA_PicParams_HEVC` and what goes with it.

use rikka_vulkan::vk;

use crate::bits::Flags;
use crate::picture::{self, Info, Picture, Reference, Request};
use crate::raw::{raw, read as read_raw};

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
    pub video: vk::H265VideoParameterSet<'static>,
    pub sequence: vk::H265SequenceParameterSet<'static>,
    pub picture: vk::H265PictureParameterSet<'static>,
    pub level: vk::H265ProfileTierLevel,
    pub kept: vk::H265DecPicBufMgr,
    /// Nothing without lists of its own.
    pub matrices: Option<vk::H265ScalingLists>,
    /// Slices name these only by their number.
    pub sets: [vk::H265ShortTermRefPicSet; MOST_SETS],
    pub info: vk::DecodeH265PictureInfo,
    /// The surfaces the lists of `info` stand for, in the same order.
    pub before: [Option<u8>; 8],
    pub after: [Option<u8>; 8],
    pub long: [Option<u8>; 8],
}

const NOBODY: u8 = 0xff;
const MARK: u8 = 0x80;

fn matrices(given: &[u8]) -> Option<vk::H265ScalingLists> {
    let given: Matrices = read_raw(given, size_of::<Matrices>())?;
    let lists = vk::H265ScalingLists {
        scaling_list4x4: given.smallest,
        scaling_list8x8: given.small,
        scaling_list16x16: given.large,
        scaling_list32x32: given.largest,
        scaling_list_dc_coef16x16: given.large_starts,
        scaling_list_dc_coef32x32: given.largest_starts,
    };
    Some(lists)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn read(request: Request<'_>) -> Option<Picture> {
    let given: PicParams = read_raw(request.parameters, size_of::<PicParams>())?;
    let mut format = Flags::new(given.format);
    let chroma = vk::H265ChromaFormatIdc::from_raw(format.take(2) as i32);
    let has_separate_planes = format.next();
    let luma_depth = format.take(3);
    let chroma_depth = format.take(3);
    let order_len = format.take(4);
    if chroma != vk::H265ChromaFormatIdc::TYPE_420 || has_separate_planes {
        return None;
    }
    let block = 1 << (u32::from(given.least_block) + 3);
    let size = [given.width, given.height].map(|side| u32::from(side) * block);

    let mut tools = Flags::new(given.tools);
    let mut sequence = vk::H265SequenceParameterSet::default();
    let has_matrices = tools.next();
    let flags = vk::H265SpsFlags::default()
        .scaling_list_enabled_flag(has_matrices)
        .amp_enabled_flag(tools.next())
        .sample_adaptive_offset_enabled_flag(tools.next())
        .pcm_enabled_flag(tools.next());
    sequence.pcm_sample_bit_depth_luma_minus1 = tools.take(4) as u8;
    sequence.pcm_sample_bit_depth_chroma_minus1 = tools.take(4) as u8;
    sequence.log2_min_pcm_luma_coding_block_size_minus3 = tools.take(2) as u8;
    sequence.log2_diff_max_min_pcm_luma_coding_block_size = tools.take(2) as u8;
    sequence.flags = flags
        .pcm_loop_filter_disabled_flag(tools.next())
        .long_term_ref_pics_present_flag(tools.next())
        .sps_temporal_mvp_enabled_flag(tools.next())
        .strong_intra_smoothing_enabled_flag(tools.next());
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
    let flags = vk::H265PpsFlags::default()
        .dependent_slice_segments_enabled_flag(has_dependent_slices)
        .output_flag_present_flag(says_output)
        .sign_data_hiding_enabled_flag(hides_signs)
        .cabac_init_present_flag(has_cabac_choice)
        .constrained_intra_pred_flag(settings.next())
        .transform_skip_enabled_flag(settings.next())
        .cu_qp_delta_enabled_flag(settings.next())
        .pps_slice_chroma_qp_offsets_present_flag(settings.next())
        .weighted_pred_flag(settings.next())
        .weighted_bipred_flag(settings.next())
        .transquant_bypass_enabled_flag(settings.next());
    let has_tiles = settings.next();
    let flags = flags
        .tiles_enabled_flag(has_tiles)
        .entropy_coding_sync_enabled_flag(settings.next())
        .uniform_spacing_flag(settings.next())
        .loop_filter_across_tiles_enabled_flag(settings.next())
        .pps_loop_filter_across_slices_enabled_flag(settings.next());
    let overrides_deblocking = settings.next();
    let has_no_deblocking = settings.next();
    let controls_deblocking =
        overrides_deblocking || has_no_deblocking || given.beta_offset != 0 || given.tc_offset != 0;
    let flags = flags
        .deblocking_filter_control_present_flag(controls_deblocking)
        .deblocking_filter_override_enabled_flag(overrides_deblocking)
        .pps_deblocking_filter_disabled_flag(has_no_deblocking)
        .lists_modification_present_flag(settings.next())
        .slice_segment_header_extension_present_flag(settings.next());
    let is_entry = settings.next();
    let is_new_sequence = settings.next();
    let matrices = request.matrices.filter(|_| has_matrices).and_then(matrices);
    let mut parameters = vk::H265PictureParameterSet {
        flags: flags.pps_scaling_list_data_present_flag(matrices.is_some()),
        num_extra_slice_header_bits: extra_bits as u8,
        num_ref_idx_l0_default_active_minus1: given.first_active,
        num_ref_idx_l1_default_active_minus1: given.second_active,
        init_qp_minus26: given.init_qp,
        diff_cu_qp_delta_depth: given.delta_depth,
        pps_cb_qp_offset: given.blue_offset,
        pps_cr_qp_offset: given.red_offset,
        pps_beta_offset_div2: given.beta_offset,
        pps_tc_offset_div2: given.tc_offset,
        log2_parallel_merge_level_minus2: given.merge_level,
        ..Default::default()
    };
    if has_tiles {
        parameters.num_tile_columns_minus1 = given.tile_columns;
        parameters.num_tile_rows_minus1 = given.tile_rows;
        parameters.column_width_minus1 = given.column_widths;
        parameters.row_height_minus1 = given.row_heights;
    }

    let level = vk::H265ProfileTierLevel {
        general_profile_idc: if luma_depth.max(chroma_depth) > 0 {
            vk::H265ProfileIdc::MAIN_10
        } else {
            vk::H265ProfileIdc::MAIN
        },
        general_level_idc: vk::H265LevelIdc::TYPE_6_2,
        ..Default::default()
    };
    let kept = vk::H265DecPicBufMgr {
        max_dec_pic_buffering_minus1: [given.most_kept; 7],
        ..Default::default()
    };

    let entries = given.references;
    let orders = given.orders;
    let references = (0..entries.len())
        .filter(|index| entries[*index] != NOBODY)
        .map(|index| {
            let info = vk::DecodeH265ReferenceInfo {
                flags: vk::DecodeH265ReferenceInfoFlags::default()
                    .used_for_long_term_reference(entries[index] & MARK != 0),
                pic_order_cnt_val: orders[index],
            };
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

    let info = vk::DecodeH265PictureInfo {
        flags: vk::DecodeH265PictureInfoFlags::default()
            .irap_pic_flag(is_entry)
            .idr_pic_flag(is_new_sequence)
            .is_reference(true)
            .short_term_ref_pic_set_sps_flag(given.set_bits == 0),
        num_delta_pocs_of_ref_rps_idx: given.set_deltas,
        pic_order_cnt_val: given.order,
        num_bits_for_st_ref_pic_set_in_slice: given.set_bits,
        ..Default::default()
    };
    let own = vk::DecodeH265ReferenceInfo {
        pic_order_cnt_val: given.order,
        ..Default::default()
    };
    Some(Picture {
        surface: given.current & !MARK,
        size,
        references,
        info: Info::Hevc(own),
        parameters: picture::Parameters::Hevc(Box::new(Parameters {
            video: vk::H265VideoParameterSet::default(),
            sequence,
            picture: parameters,
            level,
            kept,
            matrices,
            sets: [vk::H265ShortTermRefPicSet::default(); MOST_SETS],
            info,
            before: on_surface(given.before),
            after: on_surface(given.after),
            long: on_surface(given.long),
        })),
    })
}

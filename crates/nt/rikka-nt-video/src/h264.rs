//! H.264: `DXVA_PicParams_H264` and what goes with it.

use ash::vk::native::{
    StdVideoDecodeH264PictureInfo, StdVideoDecodeH264ReferenceInfo,
    StdVideoH264ChromaFormatIdc_STD_VIDEO_H264_CHROMA_FORMAT_IDC_420 as CHROMA_420,
    StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_5_2 as LEVEL, StdVideoH264PictureParameterSet,
    StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH as HIGH, StdVideoH264ScalingLists,
    StdVideoH264SequenceParameterSet,
};

use crate::bits::{Flags, Header};
use crate::picture::{self, Blank as _, Info, Picture, Reference, Request, blank};
use crate::raw::{raw, read as read_raw};

blank!(
    StdVideoDecodeH264PictureInfo,
    StdVideoDecodeH264ReferenceInfo,
    StdVideoH264PictureParameterSet,
    StdVideoH264ScalingLists,
    StdVideoH264SequenceParameterSet,
);

raw! {
    PicParams {
        width: u16,
        height: u16,
        current: u8,
        reference_count: u8,
        flags: u16,
        luma_depth: u8,
        chroma_depth: u8,
        reserved: u16,
        number: u32,
        references: [u8; 16],
        order: [i32; 2],
        reference_orders: [[i32; 2]; 16],
        init_qs: i8,
        chroma_offset: i8,
        second_chroma_offset: i8,
        goes_on: u8,
        init_qp: i8,
        first_active: u8,
        second_active: u8,
        more_reserved: u8,
        reference_numbers: [u16; 16],
        used: u32,
        missing: u16,
        frame_number: u16,
        frame_number_len: u8,
        order_kind: u8,
        order_len: u8,
        delta_order_is_zero: u8,
        direct_8x8: u8,
        entropy_coding: u8,
        order_present: u8,
        slice_groups: u8,
        slice_group_kind: u8,
        deblocking_control: u8,
        redundant_count: u8,
        yet_more_reserved: u8,
        slice_group_change: u16,
    }
    Matrices {
        small: [[u8; 16]; 6],
        large: [[u8; 64]; 2],
    }
}

/// What Vulkan wants to know of a picture of H.264.
#[derive(Clone, Copy, Debug)]
pub struct Parameters {
    pub sequence: StdVideoH264SequenceParameterSet,
    pub picture: StdVideoH264PictureParameterSet,
    pub matrices: StdVideoH264ScalingLists,
    pub info: StdVideoDecodeH264PictureInfo,
    /// Whether it is the second field of a picture decoded already.
    pub is_second_field: bool,
}

const NOBODY: u8 = 0xff;
const MARK: u8 = 0x80;

#[derive(Clone, Copy, Debug, Default)]
struct Coded {
    is_new_sequence: bool,
    sequence_number: u16,
}

fn coded(unit: &[u8], given: &PicParams, is_field: bool) -> Option<Coded> {
    const NEW_SEQUENCE: u8 = 5;
    let (&kind, slice) = unit.split_first()?;
    if kind & 0x1f != NEW_SEQUENCE {
        return Some(Coded::default());
    }
    let mut header = Header::new(slice, true);
    for _ in 0..3 {
        header.exponential()?;
    }
    header.take(u32::from(given.frame_number_len) + 4)?;
    if is_field {
        header.bit()?;
    }
    Some(Coded {
        is_new_sequence: true,
        sequence_number: header.exponential()? as u16,
    })
}

fn matrices(given: Option<&[u8]>) -> StdVideoH264ScalingLists {
    const EVERY_LIST: u16 = 0xff;
    const FLAT: u8 = 16;
    let mut lists = StdVideoH264ScalingLists::blank();
    lists.scaling_list_present_mask = EVERY_LIST;
    lists.ScalingList4x4 = [[FLAT; 16]; 6];
    lists.ScalingList8x8 = [[FLAT; 64]; 6];
    let given: Option<Matrices> = given.and_then(|bytes| read_raw(bytes, size_of::<Matrices>()));
    if let Some(given) = given {
        lists.ScalingList4x4 = given.small;
        lists.ScalingList8x8[..2].copy_from_slice(&{ given.large });
    }
    lists
}

pub(crate) fn read(request: Request<'_>) -> Option<Picture> {
    let given: PicParams = read_parameters(request.parameters)?;
    let mut flags = Flags::new(given.flags);
    let is_field = flags.next();
    let is_adaptive = flags.next();
    let _transform_of_colors = flags.next();
    let _switching = flags.next();
    let chroma = flags.take(2);
    let is_reference = flags.next();
    let constrained_intra = flags.next();
    let weighted = flags.next();
    let weighted_both = flags.take(2);
    let _consecutive = flags.next();
    let only_frames = flags.next();
    let has_large_transform = flags.next();
    let _least_size = flags.next();
    let is_intra = flags.next();
    if chroma != CHROMA_420 || given.slice_groups != 0 {
        return None;
    }
    let is_bottom = u32::from(given.current & MARK != 0) & is_field;
    let coded = request
        .bitstream
        .first_unit()
        .and_then(|unit| coded(unit, &given, is_field != 0))
        .unwrap_or_default();
    let surface = given.current & !MARK;
    let references = references(&given);

    let mut sequence = StdVideoH264SequenceParameterSet::blank();
    sequence
        .flags
        .set_direct_8x8_inference_flag(given.direct_8x8.into());
    sequence.flags.set_mb_adaptive_frame_field_flag(is_adaptive);
    sequence.flags.set_frame_mbs_only_flag(only_frames);
    sequence
        .flags
        .set_delta_pic_order_always_zero_flag(given.delta_order_is_zero.into());
    sequence.flags.set_gaps_in_frame_num_value_allowed_flag(1);
    sequence.profile_idc = HIGH;
    sequence.level_idc = LEVEL;
    sequence.chroma_format_idc = chroma;
    sequence.bit_depth_luma_minus8 = given.luma_depth;
    sequence.bit_depth_chroma_minus8 = given.chroma_depth;
    sequence.log2_max_frame_num_minus4 = given.frame_number_len;
    sequence.pic_order_cnt_type = given.order_kind.into();
    sequence.log2_max_pic_order_cnt_lsb_minus4 = given.order_len;
    sequence.max_num_ref_frames = given.reference_count;
    sequence.pic_width_in_mbs_minus1 = given.width.into();
    let rows = u32::from(given.height) + 1;
    sequence.pic_height_in_map_units_minus1 = if only_frames == 0 {
        rows.div_ceil(2) - 1
    } else {
        rows - 1
    };

    let mut parameters = StdVideoH264PictureParameterSet::blank();
    let set = &mut parameters.flags;
    set.set_transform_8x8_mode_flag(has_large_transform);
    set.set_redundant_pic_cnt_present_flag(given.redundant_count.into());
    set.set_constrained_intra_pred_flag(constrained_intra);
    set.set_deblocking_filter_control_present_flag(given.deblocking_control.into());
    set.set_weighted_pred_flag(weighted);
    set.set_bottom_field_pic_order_in_frame_present_flag(given.order_present.into());
    set.set_entropy_coding_mode_flag(given.entropy_coding.into());
    set.set_pic_scaling_matrix_present_flag(1);
    parameters.num_ref_idx_l0_default_active_minus1 = given.first_active;
    parameters.num_ref_idx_l1_default_active_minus1 = given.second_active;
    parameters.weighted_bipred_idc = weighted_both;
    parameters.pic_init_qp_minus26 = given.init_qp;
    parameters.pic_init_qs_minus26 = given.init_qs;
    parameters.chroma_qp_index_offset = given.chroma_offset;
    parameters.second_chroma_qp_index_offset = given.second_chroma_offset;

    let mut info = StdVideoDecodeH264PictureInfo::blank();
    info.flags.set_field_pic_flag(is_field);
    info.flags.set_is_intra(is_intra);
    info.flags.set_IdrPicFlag(coded.is_new_sequence.into());
    info.flags.set_bottom_field_flag(is_bottom);
    info.flags.set_is_reference(is_reference);
    let is_second_field = is_field != 0
        && references
            .iter()
            .any(|reference| reference.surface == surface);
    info.flags
        .set_complementary_field_pair(is_second_field.into());
    info.frame_num = given.frame_number;
    info.idr_pic_id = coded.sequence_number;
    info.PicOrderCnt = given.order;

    let mut own = StdVideoDecodeH264ReferenceInfo::blank();
    own.flags.set_top_field_flag(is_field & !is_bottom);
    own.flags.set_bottom_field_flag(is_field & is_bottom);
    own.FrameNum = given.frame_number;
    own.PicOrderCnt = given.order;
    Some(Picture {
        surface,
        size: [
            (u32::from(given.width) + 1) * 16,
            (u32::from(given.height) + 1) * 16,
        ],
        references,
        info: Info::H264(own),
        parameters: picture::Parameters::H264(Box::new(Parameters {
            sequence,
            picture: parameters,
            matrices: matrices(request.matrices),
            info,
            is_second_field,
        })),
    })
}

fn read_parameters(bytes: &[u8]) -> Option<PicParams> {
    read_raw(bytes, size_of::<PicParams>())
}

fn references(given: &PicParams) -> Vec<Reference> {
    let entries = given.references;
    let (numbers, orders) = (given.reference_numbers, given.reference_orders);
    entries
        .into_iter()
        .enumerate()
        .filter(|(_, entry)| *entry != NOBODY)
        .map(|(index, entry)| {
            let fields = given.used >> (2 * index);
            let (top, bottom) = (fields & 1, fields >> 1 & 1);
            let is_one = top != bottom;
            let mut info = StdVideoDecodeH264ReferenceInfo::blank();
            info.flags.set_top_field_flag(u32::from(is_one) & top);
            info.flags.set_bottom_field_flag(u32::from(is_one) & bottom);
            info.flags
                .set_used_for_long_term_reference(u32::from(entry & MARK != 0));
            info.flags
                .set_is_non_existing(u32::from(given.missing >> index & 1));
            info.FrameNum = numbers[index];
            info.PicOrderCnt = orders[index];
            Reference {
                surface: entry & !MARK,
                info: Info::H264(info),
            }
        })
        .collect()
}

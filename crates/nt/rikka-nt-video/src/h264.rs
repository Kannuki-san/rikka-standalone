//! H.264: `DXVA_PicParams_H264` and what goes with it.

use rikka_vulkan::vk;

use crate::bits::{Flags, Header};
use crate::picture::{self, Info, Picture, Reference, Request};
use crate::raw::{raw, read as read_raw};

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
    pub sequence: vk::H264SequenceParameterSet<'static>,
    pub picture: vk::H264PictureParameterSet<'static>,
    pub matrices: vk::H264ScalingLists,
    pub info: vk::DecodeH264PictureInfo,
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

fn matrices(given: Option<&[u8]>) -> vk::H264ScalingLists {
    const EVERY_LIST: u16 = 0xff;
    const FLAT: u8 = 16;
    let mut lists = vk::H264ScalingLists {
        scaling_list_present_mask: EVERY_LIST,
        scaling_list4x4: [[FLAT; 16]; 6],
        scaling_list8x8: [[FLAT; 64]; 6],
        ..Default::default()
    };
    let given: Option<Matrices> = given.and_then(|bytes| read_raw(bytes, size_of::<Matrices>()));
    if let Some(given) = given {
        lists.scaling_list4x4 = given.small;
        lists.scaling_list8x8[..2].copy_from_slice(&{ given.large });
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
    let chroma = vk::H264ChromaFormatIdc::from_raw(flags.take(2) as i32);
    let is_reference = flags.next();
    let constrained_intra = flags.next();
    let weighted = flags.next();
    let weighted_both = flags.take(2);
    let _consecutive = flags.next();
    let only_frames = flags.next();
    let has_large_transform = flags.next();
    let _least_size = flags.next();
    let is_intra = flags.next();
    if chroma != vk::H264ChromaFormatIdc::TYPE_420 || given.slice_groups != 0 {
        return None;
    }
    let is_bottom = given.current & MARK != 0 && is_field;
    let coded = request
        .bitstream
        .first_unit()
        .and_then(|unit| coded(unit, &given, is_field))
        .unwrap_or_default();
    let surface = given.current & !MARK;
    let references = references(&given);

    let mut sequence = vk::H264SequenceParameterSet {
        flags: vk::H264SpsFlags::default()
            .direct_8x8_inference_flag(given.direct_8x8 != 0)
            .mb_adaptive_frame_field_flag(is_adaptive)
            .frame_mbs_only_flag(only_frames)
            .delta_pic_order_always_zero_flag(given.delta_order_is_zero != 0)
            .gaps_in_frame_num_value_allowed_flag(true),
        profile_idc: vk::H264ProfileIdc::HIGH,
        level_idc: vk::H264LevelIdc::TYPE_5_2,
        chroma_format_idc: chroma,
        bit_depth_luma_minus8: given.luma_depth,
        bit_depth_chroma_minus8: given.chroma_depth,
        log2_max_frame_num_minus4: given.frame_number_len,
        pic_order_cnt_type: vk::H264PocType::from_raw(given.order_kind.into()),
        log2_max_pic_order_cnt_lsb_minus4: given.order_len,
        max_num_ref_frames: given.reference_count,
        pic_width_in_mbs_minus1: given.width.into(),
        ..Default::default()
    };
    let rows = u32::from(given.height) + 1;
    sequence.pic_height_in_map_units_minus1 = if only_frames {
        rows - 1
    } else {
        rows.div_ceil(2) - 1
    };

    let parameters = vk::H264PictureParameterSet {
        flags: vk::H264PpsFlags::default()
            .transform_8x8_mode_flag(has_large_transform)
            .redundant_pic_cnt_present_flag(given.redundant_count != 0)
            .constrained_intra_pred_flag(constrained_intra)
            .deblocking_filter_control_present_flag(given.deblocking_control != 0)
            .weighted_pred_flag(weighted)
            .bottom_field_pic_order_in_frame_present_flag(given.order_present != 0)
            .entropy_coding_mode_flag(given.entropy_coding != 0)
            .pic_scaling_matrix_present_flag(true),
        num_ref_idx_l0_default_active_minus1: given.first_active,
        num_ref_idx_l1_default_active_minus1: given.second_active,
        weighted_bipred_idc: vk::H264WeightedBipredIdc::from_raw(weighted_both as i32),
        pic_init_qp_minus26: given.init_qp,
        pic_init_qs_minus26: given.init_qs,
        chroma_qp_index_offset: given.chroma_offset,
        second_chroma_qp_index_offset: given.second_chroma_offset,
        ..Default::default()
    };

    let mut info = vk::DecodeH264PictureInfo::default();
    let is_second_field = is_field
        && references
            .iter()
            .any(|reference| reference.surface == surface);
    info.flags = vk::DecodeH264PictureInfoFlags::default()
        .field_pic_flag(is_field)
        .is_intra(is_intra)
        .idr_pic_flag(coded.is_new_sequence)
        .bottom_field_flag(is_bottom)
        .is_reference(is_reference)
        .complementary_field_pair(is_second_field);
    info.frame_num = given.frame_number;
    info.idr_pic_id = coded.sequence_number;
    info.pic_order_cnt = given.order;

    let own = vk::DecodeH264ReferenceInfo {
        flags: vk::DecodeH264ReferenceInfoFlags::default()
            .top_field_flag(is_field && !is_bottom)
            .bottom_field_flag(is_field && is_bottom),
        frame_num: given.frame_number,
        pic_order_cnt: given.order,
        ..Default::default()
    };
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
            let (top, bottom) = (fields & 1 != 0, fields >> 1 & 1 != 0);
            let is_one = top != bottom;
            let info = vk::DecodeH264ReferenceInfo {
                flags: vk::DecodeH264ReferenceInfoFlags::default()
                    .top_field_flag(is_one && top)
                    .bottom_field_flag(is_one && bottom)
                    .used_for_long_term_reference(entry & MARK != 0)
                    .is_non_existing(given.missing >> index & 1 != 0),
                frame_num: numbers[index],
                pic_order_cnt: orders[index],
                ..Default::default()
            };
            Reference {
                surface: entry & !MARK,
                info: Info::H264(info),
            }
        })
        .collect()
}

use std::ffi::c_void;
use std::ptr;

use rikka_vulkan::vk;

use crate::syntax::{
    COLOUR_BT709, Chain, Layout, NO_SLOT, PictureChain, Plan, RateChain, RateSettings, Reference,
};

const MACROBLOCK: u32 = 16;
const LOG2_MAX_FRAME_NUM: u8 = 16;
const MAX_FRAME_NUM: u32 = 1 << LOG2_MAX_FRAME_NUM;
const MOST_REFERENCES: u8 = 16;

const LEVELS: [(vk::H264LevelIdc, u64, u32, u32); 11] = [
    (vk::H264LevelIdc::TYPE_3_1, 108_000, 3_600, 18_000),
    (vk::H264LevelIdc::TYPE_3_2, 216_000, 5_120, 20_480),
    (vk::H264LevelIdc::TYPE_4_0, 245_760, 8_192, 32_768),
    (vk::H264LevelIdc::TYPE_4_1, 245_760, 8_192, 32_768),
    (vk::H264LevelIdc::TYPE_4_2, 522_240, 8_704, 34_816),
    (vk::H264LevelIdc::TYPE_5_0, 589_824, 22_080, 110_400),
    (vk::H264LevelIdc::TYPE_5_1, 983_040, 36_864, 184_320),
    (vk::H264LevelIdc::TYPE_5_2, 2_073_600, 36_864, 184_320),
    (vk::H264LevelIdc::TYPE_6_0, 4_177_920, 139_264, 696_320),
    (vk::H264LevelIdc::TYPE_6_1, 8_355_840, 139_264, 696_320),
    (vk::H264LevelIdc::TYPE_6_2, 16_711_680, 139_264, 696_320),
];

pub(crate) fn coded(width: u32, height: u32) -> vk::Extent2D {
    vk::Extent2D {
        width: width.next_multiple_of(MACROBLOCK),
        height: height.next_multiple_of(MACROBLOCK),
    }
}

pub(crate) fn most_references() -> u8 {
    MOST_REFERENCES
}

#[derive(Debug)]
pub(crate) struct Syntax {
    layout: Layout,
    level: vk::H264LevelIdc,
}

impl Syntax {
    pub(crate) fn new(layout: Layout, max_level: vk::H264LevelIdc) -> Syntax {
        let blocks = (layout.coded.width / MACROBLOCK) * (layout.coded.height / MACROBLOCK);
        let rate = u64::from(blocks) * u64::from(layout.frame_rate.max(1));
        let level = LEVELS
            .iter()
            .find(|(_, per_second, frame, dpb)| {
                rate <= *per_second
                    && blocks <= *frame
                    && (dpb / blocks.max(1)).min(16) >= u32::from(layout.references)
            })
            .map_or(max_level, |(level, ..)| (*level).min(max_level));
        Syntax { layout, level }
    }

    pub(crate) fn parameters(&self) -> Box<dyn Chain> {
        let layout = &self.layout;
        let vui = vk::H264SequenceParameterSetVui::default()
            .flags(
                vk::H264SpsVuiFlags::default()
                    .video_signal_type_present_flag(true)
                    .color_description_present_flag(true)
                    .bitstream_restriction_flag(true),
            )
            .video_format(5)
            .colour_primaries(COLOUR_BT709)
            .transfer_characteristics(COLOUR_BT709)
            .matrix_coefficients(COLOUR_BT709)
            .max_num_reorder_frames(0)
            .max_dec_frame_buffering(layout.references);
        let crop_right = (layout.coded.width - layout.picture.width) / 2;
        let crop_bottom = (layout.coded.height - layout.picture.height) / 2;
        let sps = vk::H264SequenceParameterSet::default()
            .flags(
                vk::H264SpsFlags::default()
                    .direct_8x8_inference_flag(true)
                    .frame_mbs_only_flag(true)
                    .gaps_in_frame_num_value_allowed_flag(true)
                    .vui_parameters_present_flag(true)
                    .frame_cropping_flag(crop_right > 0 || crop_bottom > 0),
            )
            .profile_idc(vk::H264ProfileIdc::HIGH)
            .level_idc(self.level)
            .chroma_format_idc(vk::H264ChromaFormatIdc::TYPE_420)
            .log2_max_frame_num_minus4(LOG2_MAX_FRAME_NUM - 4)
            .pic_order_cnt_type(vk::H264PocType::TYPE_2)
            .max_num_ref_frames(layout.references)
            .pic_width_in_mbs_minus1(layout.coded.width / MACROBLOCK - 1)
            .pic_height_in_map_units_minus1(layout.coded.height / MACROBLOCK - 1)
            .frame_crop_right_offset(crop_right)
            .frame_crop_bottom_offset(crop_bottom);
        let pps = vk::H264PictureParameterSet::default().flags(
            vk::H264PpsFlags::default()
                .transform_8x8_mode_flag(true)
                .deblocking_filter_control_present_flag(true)
                .entropy_coding_mode_flag(true),
        );
        let mut parts = Box::new(Parameters {
            vui,
            sps,
            pps,
            add: vk::VideoEncodeH264SessionParametersAddInfoKHR::default(),
            create: vk::VideoEncodeH264SessionParametersCreateInfoKHR::default()
                .max_std_sps_count(1)
                .max_std_pps_count(1),
        });
        parts.sps.p_sequence_parameter_set_vui = ptr::from_ref(&parts.vui);
        parts.add.std_sps_count = 1;
        parts.add.p_std_spss = ptr::from_ref(&parts.sps);
        parts.add.std_pps_count = 1;
        parts.add.p_std_ppss = ptr::from_ref(&parts.pps);
        parts.create.p_parameters_add_info = ptr::from_ref(&parts.add);
        parts
    }

    pub(crate) fn header_query(&self) -> Box<dyn Chain> {
        Box::new(HeaderQuery(
            vk::VideoEncodeH264SessionParametersGetInfoKHR::default()
                .write_std_sps(true)
                .write_std_pps(true),
        ))
    }

    pub(crate) fn rate(&self, rate: &RateSettings) -> Box<dyn RateChain> {
        let qp = |value: i32| vk::VideoEncodeH264QpKHR {
            qp_i: value,
            qp_p: value,
            qp_b: value,
        };
        let layer = vk::VideoEncodeH264RateControlLayerInfoKHR::default()
            .use_min_qp(true)
            .min_qp(qp(rate.min_qp))
            .use_max_qp(true)
            .max_qp(qp(rate.max_qp))
            .use_max_frame_size(true)
            .max_frame_size(vk::VideoEncodeH264FrameSizeKHR {
                frame_i_size: rate.max_intra_bytes,
                frame_p_size: rate.max_predicted_bytes,
                frame_b_size: rate.max_predicted_bytes,
            });
        Box::new(Rate {
            info: vk::VideoEncodeH264RateControlInfoKHR::default().temporal_layer_count(1),
            layer,
        })
    }

    pub(crate) fn picture(&self, plan: &Plan) -> Box<dyn PictureChain> {
        let frame_num = plan.order % MAX_FRAME_NUM;
        let kind = picture_type(plan.intra);
        let slice_type = match plan.intra {
            true => vk::H264SliceType::I,
            false => vk::H264SliceType::P,
        };
        let mut parts = Box::new(Picture {
            slice_header: vk::EncodeH264SliceHeader::default().slice_type(slice_type),
            slice: vk::VideoEncodeH264NaluSliceInfoKHR::default().constant_qp(plan.qp.unwrap_or(0)),
            modifications: Default::default(),
            lists: Default::default(),
            std: vk::EncodeH264PictureInfo::default()
                .flags(
                    vk::EncodeH264PictureInfoFlags::default()
                        .idr_pic_flag(plan.intra)
                        .is_reference(true),
                )
                .idr_pic_id(plan.idr_id)
                .primary_pic_type(kind)
                .frame_num(frame_num)
                .pic_order_cnt(order_count(plan.order)),
            info: vk::VideoEncodeH264PictureInfoKHR::default(),
            setup_std: vk::EncodeH264ReferenceInfo::default()
                .primary_pic_type(kind)
                .frame_num(frame_num)
                .pic_order_cnt(order_count(plan.order)),
            setup: vk::VideoEncodeH264DpbSlotInfoKHR::default(),
            reference_std: Default::default(),
            reference: vk::VideoEncodeH264DpbSlotInfoKHR::default(),
        });
        if let Some(reference) = plan.reference {
            fill_lists(&mut parts, plan.order, reference);
            parts.reference_std = vk::EncodeH264ReferenceInfo::default()
                .primary_pic_type(picture_type(reference.intra))
                .frame_num(reference.order % MAX_FRAME_NUM)
                .pic_order_cnt(order_count(reference.order));
            parts.std.p_ref_lists = ptr::from_ref(&parts.lists);
        }
        parts.slice.p_std_slice_header = ptr::from_ref(&parts.slice_header);
        parts.info.nalu_slice_entry_count = 1;
        parts.info.p_nalu_slice_entries = ptr::from_ref(&parts.slice);
        parts.info.p_std_picture_info = ptr::from_ref(&parts.std);
        parts.setup.p_std_reference_info = ptr::from_ref(&parts.setup_std);
        parts.reference.p_std_reference_info = ptr::from_ref(&parts.reference_std);
        parts
    }
}

fn fill_lists(parts: &mut Picture, order: u32, reference: Reference) {
    let mut first = [NO_SLOT; 32];
    first[0] = reference.slot;
    parts.lists = vk::EncodeH264ReferenceListsInfo::default()
        .ref_pic_list0(first)
        .ref_pic_list1([NO_SLOT; 32]);
    let distance = order.wrapping_sub(reference.order) % MAX_FRAME_NUM;
    if distance > 1 {
        parts.modifications = [
            vk::EncodeH264RefListModEntry::default()
                .modification_of_pic_nums_idc(vk::H264ModificationOfPicNumsIdc::SHORT_TERM_SUBTRACT)
                .abs_diff_pic_num_minus1((distance - 1) as u16),
            vk::EncodeH264RefListModEntry::default()
                .modification_of_pic_nums_idc(vk::H264ModificationOfPicNumsIdc::END),
        ];
        parts.lists.flags = vk::EncodeH264ReferenceListsInfoFlags::default()
            .ref_pic_list_modification_flag_l0(true);
        parts.lists.ref_list0_mod_op_count = 2;
        parts.lists.p_ref_list0_mod_operations = parts.modifications.as_ptr();
    }
}

fn picture_type(intra: bool) -> vk::H264PictureType {
    match intra {
        true => vk::H264PictureType::IDR,
        false => vk::H264PictureType::P,
    }
}

fn order_count(order: u32) -> i32 {
    (order.wrapping_mul(2) & 0x7FFF_FFFF) as i32
}

struct Parameters {
    vui: vk::H264SequenceParameterSetVui<'static>,
    sps: vk::H264SequenceParameterSet<'static>,
    pps: vk::H264PictureParameterSet<'static>,
    add: vk::VideoEncodeH264SessionParametersAddInfoKHR<'static>,
    create: vk::VideoEncodeH264SessionParametersCreateInfoKHR<'static>,
}

impl Chain for Parameters {
    fn next(&self) -> *const c_void {
        ptr::from_ref(&self.create).cast()
    }
}

struct HeaderQuery(vk::VideoEncodeH264SessionParametersGetInfoKHR<'static>);

impl Chain for HeaderQuery {
    fn next(&self) -> *const c_void {
        ptr::from_ref(&self.0).cast()
    }
}

struct Rate {
    info: vk::VideoEncodeH264RateControlInfoKHR<'static>,
    layer: vk::VideoEncodeH264RateControlLayerInfoKHR<'static>,
}

impl RateChain for Rate {
    fn info(&self) -> *const c_void {
        ptr::from_ref(&self.info).cast()
    }

    fn layer(&self) -> *const c_void {
        ptr::from_ref(&self.layer).cast()
    }
}

struct Picture {
    slice_header: vk::EncodeH264SliceHeader<'static>,
    slice: vk::VideoEncodeH264NaluSliceInfoKHR<'static>,
    modifications: [vk::EncodeH264RefListModEntry; 2],
    lists: vk::EncodeH264ReferenceListsInfo<'static>,
    std: vk::EncodeH264PictureInfo<'static>,
    info: vk::VideoEncodeH264PictureInfoKHR<'static>,
    setup_std: vk::EncodeH264ReferenceInfo,
    setup: vk::VideoEncodeH264DpbSlotInfoKHR<'static>,
    reference_std: vk::EncodeH264ReferenceInfo,
    reference: vk::VideoEncodeH264DpbSlotInfoKHR<'static>,
}

impl PictureChain for Picture {
    fn info(&self) -> *const c_void {
        ptr::from_ref(&self.info).cast()
    }

    fn setup(&self) -> *const c_void {
        ptr::from_ref(&self.setup).cast()
    }

    fn reference(&self) -> *const c_void {
        ptr::from_ref(&self.reference).cast()
    }
}

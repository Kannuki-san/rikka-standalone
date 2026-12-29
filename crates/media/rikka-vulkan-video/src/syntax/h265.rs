use std::ffi::c_void;
use std::ptr;

use rikka_gpu::{VideoChroma, VideoDepth};
use rikka_vulkan::vk;

use crate::syntax::{
    COLOUR_BT709, Chain, Layout, NO_SLOT, PictureChain, Plan, RateChain, RateSettings,
};

const SMALLEST_CODING_BLOCK: u32 = 8;
const LOG2_MAX_ORDER_LSB: u8 = 16;
const LARGEST_DPB: u8 = 16;
const MOST_REFERENCES: u8 = LARGEST_DPB - 2;
const MERGE_CANDIDATES: u8 = 5;

const LEVELS: [(vk::H265LevelIdc, u64, u64); 13] = [
    (vk::H265LevelIdc::TYPE_1_0, 36_864, 552_960),
    (vk::H265LevelIdc::TYPE_2_0, 122_880, 3_686_400),
    (vk::H265LevelIdc::TYPE_2_1, 245_760, 7_372_800),
    (vk::H265LevelIdc::TYPE_3_0, 552_960, 16_588_800),
    (vk::H265LevelIdc::TYPE_3_1, 983_040, 33_177_600),
    (vk::H265LevelIdc::TYPE_4_0, 2_228_224, 66_846_720),
    (vk::H265LevelIdc::TYPE_4_1, 2_228_224, 133_693_440),
    (vk::H265LevelIdc::TYPE_5_0, 8_912_896, 267_386_880),
    (vk::H265LevelIdc::TYPE_5_1, 8_912_896, 534_773_760),
    (vk::H265LevelIdc::TYPE_5_2, 8_912_896, 1_069_547_520),
    (vk::H265LevelIdc::TYPE_6_0, 35_651_584, 1_069_547_520),
    (vk::H265LevelIdc::TYPE_6_1, 35_651_584, 2_139_095_040),
    (vk::H265LevelIdc::TYPE_6_2, 35_651_584, 4_278_190_080),
];

pub(crate) fn coded(width: u32, height: u32, granularity: vk::Extent2D) -> vk::Extent2D {
    let across = SMALLEST_CODING_BLOCK.max(granularity.width);
    let down = SMALLEST_CODING_BLOCK.max(granularity.height);
    vk::Extent2D {
        width: width.next_multiple_of(across),
        height: height.next_multiple_of(down),
    }
}

pub(crate) fn most_references() -> u8 {
    MOST_REFERENCES
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Blocks {
    pub(crate) coding_log2: u8,
    pub(crate) smallest_transform_log2: u8,
    pub(crate) largest_transform_log2: u8,
}

impl Blocks {
    pub(crate) fn choose(
        ctb: vk::VideoEncodeH265CtbSizeFlagsKHR,
        transform: vk::VideoEncodeH265TransformBlockSizeFlagsKHR,
    ) -> Blocks {
        let coding_log2 = [
            (vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_32, 5),
            (vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_64, 6),
            (vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_16, 4),
        ]
        .into_iter()
        .find(|(flag, _)| ctb.contains(*flag))
        .map_or(5, |(_, log2)| log2);
        let sizes = [
            (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_4, 2),
            (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_8, 3),
            (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_16, 4),
            (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_32, 5),
        ];
        let supported = || sizes.iter().filter(|(flag, _)| transform.contains(*flag));
        let smallest = supported().map(|(_, log2)| *log2).min().unwrap_or(2);
        let largest = supported().map(|(_, log2)| *log2).max().unwrap_or(5);
        Blocks {
            coding_log2,
            smallest_transform_log2: smallest,
            largest_transform_log2: largest.min(coding_log2),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Syntax {
    layout: Layout,
    level: vk::H265LevelIdc,
    blocks: Blocks,
    syntax: vk::VideoEncodeH265StdFlagsKHR,
}

impl Syntax {
    pub(crate) fn new(
        layout: Layout,
        max_level: vk::H265LevelIdc,
        blocks: Blocks,
        syntax: vk::VideoEncodeH265StdFlagsKHR,
    ) -> Syntax {
        let samples = u64::from(layout.coded.width) * u64::from(layout.coded.height);
        let rate = samples * u64::from(layout.frame_rate.max(1));
        let pictures = u64::from(layout.references) + 1;
        let level = LEVELS
            .iter()
            .find(|(_, largest, per_second)| {
                let dpb = match samples {
                    size if size * 4 <= *largest => u64::from(LARGEST_DPB),
                    size if size * 2 <= *largest => 12,
                    size if size * 4 <= *largest * 3 => 8,
                    _ => 6,
                };
                samples <= *largest && rate <= *per_second && pictures <= dpb
            })
            .map_or(max_level, |(level, ..)| (*level).min(max_level));
        Syntax {
            layout,
            level,
            blocks,
            syntax,
        }
    }

    fn sample_adaptive_offset(&self) -> bool {
        self.syntax
            .contains(vk::VideoEncodeH265StdFlagsKHR::SAMPLE_ADAPTIVE_OFFSET_ENABLED_FLAG_SET)
    }

    pub(crate) fn parameters(&self) -> Box<dyn Chain> {
        let layout = &self.layout;
        let blocks = self.blocks;
        let tier = vk::H265ProfileTierLevel::default()
            .flags(
                vk::H265ProfileTierLevelFlags::default()
                    .general_progressive_source_flag(true)
                    .general_frame_only_constraint_flag(true),
            )
            .general_profile_idc(layout.format.h265_profile())
            .general_level_idc(self.level);
        let mut buffering = vk::H265DecPicBufMgr::default();
        buffering.max_dec_pic_buffering_minus1[0] = layout.references;
        let vps = vk::H265VideoParameterSet::default().flags(
            vk::H265VpsFlags::default()
                .vps_temporal_id_nesting_flag(true)
                .vps_sub_layer_ordering_info_present_flag(true),
        );
        let vui = vk::H265SequenceParameterSetVui::default()
            .flags(
                vk::H265SpsVuiFlags::default()
                    .video_signal_type_present_flag(true)
                    .colour_description_present_flag(true),
            )
            .video_format(5)
            .colour_primaries(COLOUR_BT709)
            .transfer_characteristics(COLOUR_BT709)
            .matrix_coeffs(COLOUR_BT709);
        let (chroma_format, chroma_side) = match layout.format.chroma {
            VideoChroma::Yuv420 => (vk::H265ChromaFormatIdc::TYPE_420, 2),
            VideoChroma::Yuv444 => (vk::H265ChromaFormatIdc::TYPE_444, 1),
        };
        let deeper = match layout.format.depth {
            VideoDepth::Eight => 0,
            VideoDepth::Ten => 2,
        };
        let depth = blocks.coding_log2 - blocks.smallest_transform_log2;
        let crop_right = (layout.coded.width - layout.picture.width) / chroma_side;
        let crop_bottom = (layout.coded.height - layout.picture.height) / chroma_side;
        let sps = vk::H265SequenceParameterSet::default()
            .flags(
                vk::H265SpsFlags::default()
                    .sps_temporal_id_nesting_flag(true)
                    .sps_sub_layer_ordering_info_present_flag(true)
                    .amp_enabled_flag(true)
                    .sample_adaptive_offset_enabled_flag(self.sample_adaptive_offset())
                    .strong_intra_smoothing_enabled_flag(true)
                    .vui_parameters_present_flag(true)
                    .conformance_window_flag(crop_right > 0 || crop_bottom > 0),
            )
            .chroma_format_idc(chroma_format)
            .bit_depth_luma_minus8(deeper)
            .bit_depth_chroma_minus8(deeper)
            .pic_width_in_luma_samples(layout.coded.width)
            .pic_height_in_luma_samples(layout.coded.height)
            .log2_max_pic_order_cnt_lsb_minus4(LOG2_MAX_ORDER_LSB - 4)
            .log2_min_luma_coding_block_size_minus3(0)
            .log2_diff_max_min_luma_coding_block_size(blocks.coding_log2 - 3)
            .log2_min_luma_transform_block_size_minus2(blocks.smallest_transform_log2 - 2)
            .log2_diff_max_min_luma_transform_block_size(
                blocks.largest_transform_log2 - blocks.smallest_transform_log2,
            )
            .max_transform_hierarchy_depth_inter(depth)
            .max_transform_hierarchy_depth_intra(depth)
            .conf_win_right_offset(crop_right)
            .conf_win_bottom_offset(crop_bottom);
        let transform_skip = self
            .syntax
            .contains(vk::VideoEncodeH265StdFlagsKHR::TRANSFORM_SKIP_ENABLED_FLAG_SET);
        let pps = vk::H265PictureParameterSet::default().flags(
            vk::H265PpsFlags::default()
                .cu_qp_delta_enabled_flag(true)
                .transform_skip_enabled_flag(transform_skip)
                .pps_loop_filter_across_slices_enabled_flag(true),
        );
        let mut parts = Box::new(Parameters {
            tier,
            buffering,
            vps,
            vui,
            sps,
            pps,
            add: vk::VideoEncodeH265SessionParametersAddInfoKHR::default(),
            create: vk::VideoEncodeH265SessionParametersCreateInfoKHR::default()
                .max_std_vps_count(1)
                .max_std_sps_count(1)
                .max_std_pps_count(1),
        });
        parts.vps.p_dec_pic_buf_mgr = ptr::from_ref(&parts.buffering);
        parts.vps.p_profile_tier_level = ptr::from_ref(&parts.tier);
        parts.sps.p_profile_tier_level = ptr::from_ref(&parts.tier);
        parts.sps.p_dec_pic_buf_mgr = ptr::from_ref(&parts.buffering);
        parts.sps.p_sequence_parameter_set_vui = ptr::from_ref(&parts.vui);
        parts.add.std_vps_count = 1;
        parts.add.p_std_vpss = ptr::from_ref(&parts.vps);
        parts.add.std_sps_count = 1;
        parts.add.p_std_spss = ptr::from_ref(&parts.sps);
        parts.add.std_pps_count = 1;
        parts.add.p_std_ppss = ptr::from_ref(&parts.pps);
        parts.create.p_parameters_add_info = ptr::from_ref(&parts.add);
        parts
    }

    pub(crate) fn header_query(&self) -> Box<dyn Chain> {
        Box::new(HeaderQuery(
            vk::VideoEncodeH265SessionParametersGetInfoKHR::default()
                .write_std_vps(true)
                .write_std_sps(true)
                .write_std_pps(true),
        ))
    }

    pub(crate) fn rate(&self, rate: &RateSettings) -> Box<dyn RateChain> {
        let qp = |value: i32| vk::VideoEncodeH265QpKHR {
            qp_i: value,
            qp_p: value,
            qp_b: value,
        };
        let layer = vk::VideoEncodeH265RateControlLayerInfoKHR::default()
            .use_min_qp(true)
            .min_qp(qp(rate.min_qp))
            .use_max_qp(true)
            .max_qp(qp(rate.max_qp))
            .use_max_frame_size(true)
            .max_frame_size(vk::VideoEncodeH265FrameSizeKHR {
                frame_i_size: rate.max_intra_bytes,
                frame_p_size: rate.max_predicted_bytes,
                frame_b_size: rate.max_predicted_bytes,
            });
        Box::new(Rate {
            info: vk::VideoEncodeH265RateControlInfoKHR::default().sub_layer_count(1),
            layer,
        })
    }

    pub(crate) fn picture(&self, plan: &Plan) -> Box<dyn PictureChain> {
        let kind = picture_type(plan.intra);
        let order = order_count(plan.order);
        let sample_adaptive_offset = self.sample_adaptive_offset();
        let slice_type = match plan.intra {
            true => vk::H265SliceType::I,
            false => vk::H265SliceType::P,
        };
        let mut parts = Box::new(Picture {
            slice_header: vk::EncodeH265SliceSegmentHeader::default()
                .flags(
                    vk::EncodeH265SliceSegmentHeaderFlags::default()
                        .first_slice_segment_in_pic_flag(true)
                        .slice_sao_luma_flag(sample_adaptive_offset)
                        .slice_sao_chroma_flag(sample_adaptive_offset)
                        .slice_loop_filter_across_slices_enabled_flag(true),
                )
                .slice_type(slice_type)
                .max_num_merge_cand(MERGE_CANDIDATES),
            slice: vk::VideoEncodeH265NaluSliceSegmentInfoKHR::default()
                .constant_qp(plan.qp.unwrap_or(0)),
            references: Default::default(),
            lists: Default::default(),
            std: vk::EncodeH265PictureInfo::default()
                .flags(
                    vk::EncodeH265PictureInfoFlags::default()
                        .is_reference(true)
                        .irap_pic_flag(plan.intra)
                        .pic_output_flag(true),
                )
                .pic_type(kind)
                .pic_order_cnt_val(order),
            info: vk::VideoEncodeH265PictureInfoKHR::default(),
            setup_std: vk::EncodeH265ReferenceInfo::default()
                .pic_type(kind)
                .pic_order_cnt_val(order),
            setup: vk::VideoEncodeH265DpbSlotInfoKHR::default(),
            reference_std: Default::default(),
            reference: vk::VideoEncodeH265DpbSlotInfoKHR::default(),
        });
        if let Some(reference) = plan.reference {
            let mut kept = plan.kept.clone();
            kept.sort_by_key(|kept| std::cmp::Reverse(kept.order));
            kept.dedup_by_key(|kept| kept.order);
            kept.truncate(usize::from(MOST_REFERENCES));
            let rps = &mut parts.references;
            let mut previous = plan.order;
            for (index, held) in kept.iter().enumerate() {
                rps.delta_poc_s0_minus1[index] = (previous - held.order - 1) as u16;
                previous = held.order;
                if held.order == reference.order {
                    rps.used_by_curr_pic_s0_flag |= 1 << index;
                }
            }
            rps.num_negative_pics = kept.len() as u8;
            let mut first = [NO_SLOT; 15];
            first[0] = reference.slot;
            parts.lists = vk::EncodeH265ReferenceListsInfo::default()
                .ref_pic_list0(first)
                .ref_pic_list1([NO_SLOT; 15]);
            parts.reference_std = vk::EncodeH265ReferenceInfo::default()
                .pic_type(picture_type(reference.intra))
                .pic_order_cnt_val(order_count(reference.order));
            parts.std.p_ref_lists = ptr::from_ref(&parts.lists);
        }
        parts.std.p_short_term_ref_pic_set = ptr::from_ref(&parts.references);
        parts.slice.p_std_slice_segment_header = ptr::from_ref(&parts.slice_header);
        parts.info.nalu_slice_segment_entry_count = 1;
        parts.info.p_nalu_slice_segment_entries = ptr::from_ref(&parts.slice);
        parts.info.p_std_picture_info = ptr::from_ref(&parts.std);
        parts.setup.p_std_reference_info = ptr::from_ref(&parts.setup_std);
        parts.reference.p_std_reference_info = ptr::from_ref(&parts.reference_std);
        parts
    }
}

fn picture_type(intra: bool) -> vk::H265PictureType {
    match intra {
        true => vk::H265PictureType::IDR,
        false => vk::H265PictureType::P,
    }
}

fn order_count(order: u32) -> i32 {
    (order & 0x7FFF_FFFF) as i32
}

struct Parameters {
    tier: vk::H265ProfileTierLevel,
    buffering: vk::H265DecPicBufMgr,
    vps: vk::H265VideoParameterSet<'static>,
    vui: vk::H265SequenceParameterSetVui<'static>,
    sps: vk::H265SequenceParameterSet<'static>,
    pps: vk::H265PictureParameterSet<'static>,
    add: vk::VideoEncodeH265SessionParametersAddInfoKHR<'static>,
    create: vk::VideoEncodeH265SessionParametersCreateInfoKHR<'static>,
}

impl Chain for Parameters {
    fn next(&self) -> *const c_void {
        ptr::from_ref(&self.create).cast()
    }
}

struct HeaderQuery(vk::VideoEncodeH265SessionParametersGetInfoKHR<'static>);

impl Chain for HeaderQuery {
    fn next(&self) -> *const c_void {
        ptr::from_ref(&self.0).cast()
    }
}

struct Rate {
    info: vk::VideoEncodeH265RateControlInfoKHR<'static>,
    layer: vk::VideoEncodeH265RateControlLayerInfoKHR<'static>,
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
    slice_header: vk::EncodeH265SliceSegmentHeader<'static>,
    slice: vk::VideoEncodeH265NaluSliceSegmentInfoKHR<'static>,
    references: vk::H265ShortTermRefPicSet,
    lists: vk::EncodeH265ReferenceListsInfo,
    std: vk::EncodeH265PictureInfo<'static>,
    info: vk::VideoEncodeH265PictureInfoKHR<'static>,
    setup_std: vk::EncodeH265ReferenceInfo,
    setup: vk::VideoEncodeH265DpbSlotInfoKHR<'static>,
    reference_std: vk::EncodeH265ReferenceInfo,
    reference: vk::VideoEncodeH265DpbSlotInfoKHR<'static>,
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

use rikka_android_interfaces::android::hardware::common::NativeHandle;
use rikka_android_interfaces::android::hardware::media::c2::frame_data::END_OF_STREAM;
use rikka_android_interfaces::android::hardware::media::c2::{
    BaseBlock, Block, Buffer, FrameData, Params, Status, Work, WorkBundle, WorkOrdinal, Worklet,
};
use rikka_android_types::HardwareBuffer;

use crate::interface::no_params;
use crate::params::{Param, RECTANGLE};

const INCOMPLETE: i32 =
    rikka_android_interfaces::android::hardware::media::c2::frame_data::FLAG_INCOMPLETE;

/// What an app wants decoded.
#[derive(Clone, Debug)]
pub(crate) struct Task {
    pub(crate) flags: i32,
    pub(crate) ordinal: WorkOrdinal,
    pub(crate) data: Vec<u8>,
}

/// A picture for an app.
#[derive(Debug)]
pub(crate) struct Picture {
    pub(crate) buffer: HardwareBuffer,
    pub(crate) size: [u32; 2],
    pub(crate) color: Param,
}

impl Task {
    pub(crate) fn new(input: Option<FrameData>, data: Vec<u8>) -> Self {
        let input = input.unwrap_or_default();
        Self {
            flags: input.flags,
            ordinal: input.ordinal.unwrap_or_default(),
            data,
        }
    }

    pub(crate) fn number(&self) -> i64 {
        self.ordinal.frame_index
    }

    pub(crate) fn ends(&self) -> bool {
        self.flags & END_OF_STREAM != 0
    }

    fn work(&self, flags: i32, buffers: Vec<Buffer>, changes: &[Param]) -> Work {
        let frame = |flags, buffers, changes| FrameData {
            flags,
            ordinal: Some(self.ordinal.clone()),
            buffers,
            config_update: Some(changes),
            info_buffers: Vec::new(),
        };
        let output = frame(flags, buffers, blob([changes].concat().as_slice()));
        Work {
            chain_info: Some(Vec::new()),
            input: Some(frame(self.flags, Vec::new(), no_params())),
            worklets: vec![Worklet {
                component_id: 0,
                tunings: Some(Vec::new()),
                failures: Vec::new(),
                output: Some(output),
            }],
            worklets_processed: 1,
            result: Some(Status::default()),
        }
    }

    pub(crate) fn untouched(&self) -> Work {
        Work {
            worklets_processed: 0,
            ..self.work(0, Vec::new(), &[])
        }
    }

    pub(crate) fn without_picture(&self) -> WorkBundle {
        WorkBundle {
            works: vec![self.work(self.flags & END_OF_STREAM, Vec::new(), &[])],
            base_blocks: Vec::new(),
        }
    }

    pub(crate) fn with_picture(
        &self,
        picture: Picture,
        changes: &[Param],
        is_last: bool,
    ) -> WorkBundle {
        let [width, height] = picture.size;
        let shown = Param::new(RECTANGLE, [0, 0, width, height]);
        let buffer = Buffer {
            info: Some(blob(&[picture.color])),
            blocks: vec![Block {
                index: 0,
                meta: Some(blob(&[shown])),
                fence: Some(NativeHandle::default()),
            }],
        };
        let flags = if is_last { 0 } else { INCOMPLETE };
        WorkBundle {
            works: vec![self.work(flags, vec![buffer], changes)],
            base_blocks: vec![BaseBlock::HwbBlock(Some(picture.buffer))],
        }
    }
}

fn blob(all: &[Param]) -> Params {
    Params {
        params: Some(Param::blob(all)),
    }
}

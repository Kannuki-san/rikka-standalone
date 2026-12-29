const INFO: u32 = 0xc000_0000;
const TUNING: u32 = 0x4000_0000;
const FOR_ALL: u32 = 0x2000_0000;
const OF_OUTPUT: u32 = 0x1000_0000;
const OF_STREAM: u32 = 0x0200_0000;
const IS_LIST: u32 = 0x0001_0000;

pub(crate) const RECTANGLE: u32 = INFO | FOR_ALL | 1;
pub(crate) const PICTURE_SIZE: u32 = INFO | OF_OUTPUT | OF_STREAM | 0x1800;
pub(crate) const COLOR: u32 = INFO | OF_OUTPUT | OF_STREAM | 0x1809;
pub(crate) const CODED_COLOR: u32 = INFO | OF_STREAM | 0x1809;
pub(crate) const DEFAULT_COLOR: u32 = TUNING | OF_OUTPUT | OF_STREAM | 0x180b;
pub(crate) const DELAY: u32 = TUNING | OF_OUTPUT | 0x80e;
pub(crate) const BLOCK_POOLS: u32 = TUNING | OF_OUTPUT | IS_LIST | 0x81a;

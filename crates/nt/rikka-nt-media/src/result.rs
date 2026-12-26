use rikka_nt_com::HResult;

pub(crate) const INVALID_STREAM: HResult = HResult(0xc00d_36b3);
pub(crate) const INVALID_TYPE: HResult = HResult(0xc00d_36b4);
pub(crate) const NOT_ACCEPTING: HResult = HResult(0xc00d_36b5);
pub(crate) const NO_MORE_TYPES: HResult = HResult(0xc00d_36b9);
pub(crate) const BUFFER_TOO_SMALL: HResult = HResult(0xc00d_36b1);
pub(crate) const TYPE_NOT_SET: HResult = HResult(0xc00d_6d60);
pub(crate) const STREAM_CHANGE: HResult = HResult(0xc00d_6d61);
pub(crate) const NEED_MORE_INPUT: HResult = HResult(0xc00d_6d72);

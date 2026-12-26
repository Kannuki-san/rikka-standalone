use rikka_nt_com::HResult;

pub(crate) const NOT_INITIALIZED: HResult = HResult(0x8889_0001);
pub(crate) const ALREADY_INITIALIZED: HResult = HResult(0x8889_0002);
pub(crate) const WRONG_ENDPOINT_TYPE: HResult = HResult(0x8889_0003);
pub(crate) const DEVICE_INVALIDATED: HResult = HResult(0x8889_0004);
pub(crate) const NOT_STOPPED: HResult = HResult(0x8889_0005);
pub(crate) const BUFFER_TOO_LARGE: HResult = HResult(0x8889_0006);
pub(crate) const OUT_OF_ORDER: HResult = HResult(0x8889_0007);
pub(crate) const UNSUPPORTED_FORMAT: HResult = HResult(0x8889_0008);
pub(crate) const INVALID_SIZE: HResult = HResult(0x8889_0009);
pub(crate) const BUFFER_OPERATION_PENDING: HResult = HResult(0x8889_000b);
pub(crate) const ENDPOINT_CREATE_FAILED: HResult = HResult(0x8889_000f);
pub(crate) const EVENT_NOT_EXPECTED: HResult = HResult(0x8889_0011);
pub(crate) const EVENT_NOT_SET: HResult = HResult(0x8889_0014);
pub(crate) const BUFFER_EMPTY: HResult = HResult(0x0889_0001);

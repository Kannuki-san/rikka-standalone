use rikka_nt_com::HResult;

pub(super) const ALREADY_CONNECTED: HResult = HResult(0x8004_0204);
pub(super) const NO_ACCEPTABLE_TYPES: HResult = HResult(0x8004_0207);
pub(super) const WRONG_DIRECTION: HResult = HResult(0x8004_0208);
pub(super) const NOT_CONNECTED: HResult = HResult(0x8004_0209);
pub(super) const NO_SUCH_PIN: HResult = HResult(0x8004_0216);
pub(super) const NOT_STOPPED: HResult = HResult(0x8004_0224);
pub(super) const WRONG_STATE: HResult = HResult(0x8004_0227);
pub(super) const TYPE_NOT_ACCEPTED: HResult = HResult(0x8004_022a);

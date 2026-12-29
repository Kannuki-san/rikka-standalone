use rikka_android_binder::Error;
use rikka_android_interfaces::android::hardware::media::c2::status::{
    BAD_STATE, CORRUPTED, NO_INIT, NOT_FOUND,
};

pub(crate) fn unknown(name: &str) -> Error {
    Error::service_specific(NOT_FOUND, format!("no component {name}"))
}

pub(crate) fn not_ready(error: impl ToString) -> Error {
    Error::service_specific(NO_INIT, error.to_string())
}

pub(crate) fn wrong_state() -> Error {
    Error::service_specific(BAD_STATE, "component does not run")
}

pub(crate) fn corrupted(why: &str) -> Error {
    Error::service_specific(CORRUPTED, why)
}

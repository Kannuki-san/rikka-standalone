use rikka_nt_kernel::subsystem::User;

use super::calls::Owner;
use crate::driver::result;

pub(super) fn view_hazard(_owner: Owner, _view: u64, _resource: u64) {}

pub(super) fn resource_hazard(_owner: Owner, _resource: u64) {}

pub(super) fn text_filter_size(_owner: Owner, _width: u32, _height: u32) {}

pub(super) fn min_lod(_owner: Owner, _resource: u64, _level: f32) {}

pub(super) fn discard(_owner: Owner, _kind: u32, _what: u64, _areas: User<[i32; 4]>, _count: u32) {}

pub(super) fn debug_binary(_owner: Owner, _shader: u64, _len: u32, _bytes: User<u8>) {}

pub(super) fn marker(_owner: Owner) {}

pub(super) fn marker_mode(_owner: Owner, _kind: u32, _flags: u32) {}

pub(super) fn protect(_owner: Owner, _resource: u64, _is_on: u32) {}

pub(super) fn protect_all(_owner: Owner, _is_on: u32) {}

pub(super) fn layout(
    _owner: Owner,
    _resource: u64,
    _count: u32,
    allocation: User<u32>,
    layout: User<u32>,
    first_packed: User<u32>,
    _subresources: u64,
) {
    for told in [allocation, layout, first_packed] {
        if let Some(told) = told.given() {
            let _ = told.write(0);
        }
    }
}

pub(super) fn shader_comment(_owner: Owner, _shader: u64, _to: u64, _len: u64) -> u32 {
    result::INVALID_ARGUMENT
}

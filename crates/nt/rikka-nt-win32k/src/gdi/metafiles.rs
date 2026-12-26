use std::sync::Arc;

use rikka_nt_kernel::subsystem::User;

use super::gdi;
use super::table::{GdiObject, Metafile, Owner};

pub(crate) fn keep(
    kind: u32,
    len: u32,
    from: User<u8>,
    mapping: u32,
    width: i32,
    height: i32,
) -> u32 {
    const MOST: u32 = 1 << 28;
    let bytes = if len <= MOST {
        from.read_all(len as usize).ok()
    } else {
        None
    };
    let Some((gdi, bytes)) = gdi().zip(bytes) else {
        return 0;
    };
    let metafile = Metafile {
        kind,
        mapping,
        size: [width, height],
        bytes: Arc::new(bytes),
    };
    gdi.enter(GdiObject::Metafile(metafile), 0, Owner::Everyone)
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn bytes(
    handle: u32,
    len: u32,
    to: User<u8>,
    kind: User<u32>,
    mapping: User<u32>,
    width: User<i32>,
    height: User<i32>,
) -> u32 {
    let Some(GdiObject::Metafile(metafile)) = gdi().and_then(|gdi| gdi.get(handle)) else {
        return 0;
    };
    let count = metafile.bytes.len() as u32;
    if len == 0 || to.is_null() {
        return count;
    }
    if len < count {
        return 0;
    }
    let [across, down] = metafile.size;
    let told = to
        .write_all(&metafile.bytes)
        .and_then(|()| kind.write(metafile.kind))
        .and_then(|()| mapping.write(metafile.mapping))
        .and_then(|()| width.write(across))
        .and_then(|()| height.write(down));
    told.map_or(0, |()| count)
}

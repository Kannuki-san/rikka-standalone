use std::sync::OnceLock;

use rikka_nt_kernel::subsystem::call_user;

use crate::messages::Block;

const CLIENT_LOAD_LIBRARY: u32 = 75;
const LIBRARY: &str = "C:\\Windows\\System32\\uxtheme.dll";
const START: &str = "ThemeInitApiHook";

pub(crate) fn load() -> bool {
    static IS_LOADED: OnceLock<bool> = OnceLock::new();
    if let Some(is_loaded) = IS_LOADED.get() {
        return *is_loaded;
    }
    let is_loaded = call_library();
    *IS_LOADED.get_or_init(|| is_loaded)
}

fn call_library() -> bool {
    const FIRST_NAME_AT: usize = 0x28;
    const SECOND_NAME_AT: usize = 0x38;
    const BUFFER_AT: usize = 8;
    let name = |text: &str| {
        let units = text.encode_utf16().chain([0]);
        units.flat_map(u16::to_le_bytes).collect::<Vec<u8>>()
    };
    let len_of = |name: &[u8]| (name.len() as u64 - 2) | (name.len() as u64) << 16;
    let (library, start) = (name(LIBRARY), name(START));
    let block = Block::captured(CLIENT_LOAD_LIBRARY)
        .words(&[len_of(&library), 0, len_of(&start), 0])
        .behind(FIRST_NAME_AT + BUFFER_AT, &library)
        .behind(SECOND_NAME_AT + BUFFER_AT, &start);
    let loaded = call_user(block.callback, block.bytes.len(), |at| block.at(at));
    loaded
        .inspect_err(|status| tracing::warn!(%status, "failed to load library of themes"))
        .is_ok_and(|answer| {
            let module = answer.first_chunk().copied().map(u64::from_le_bytes);
            module.is_some_and(|module| module != 0)
        })
}

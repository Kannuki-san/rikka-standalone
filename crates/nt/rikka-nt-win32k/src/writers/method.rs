use std::collections::BTreeMap;

use rikka_nt_abi::Plain;
use rikka_nt_shared::Mutex;

const FILE: &str = "msctf.dll";
const PRODUCT_VERSION: u32 = 0xa_0000;
const WINDOWS_VERSION: u32 = 0x4_0000;
const IS_FRAMEWORK: u32 = 2;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Method {
    layout: u64,
    abilities: [u32; 7],
    window_class: [u16; 16],
    first_conversion: u32,
    is_open_first: u32,
    stage: u32,
    product: u32,
    windows: u32,
    description: [u16; 50],
    file: [u16; 80],
    flags: u32,
}

const _: () = assert!(size_of::<Method>() == 0x160);

unsafe impl Plain for Method {}

impl Method {
    fn new(layout: u64) -> Self {
        let mut file = [0; 80];
        for (to, unit) in file.iter_mut().zip(FILE.encode_utf16()) {
            *to = unit;
        }
        Self {
            layout,
            abilities: [0; 7],
            window_class: [0; 16],
            first_conversion: 0,
            is_open_first: 0,
            stage: 0,
            product: PRODUCT_VERSION,
            windows: WINDOWS_VERSION,
            description: [0; 50],
            file,
            flags: IS_FRAMEWORK,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Methods(Mutex<BTreeMap<u64, Method>>);

impl Methods {
    pub(crate) fn answer(&self, question: &Method) -> Method {
        let known = self.0.lock().get(&question.layout).copied();
        known.unwrap_or_else(|| Method::new(question.layout))
    }

    pub(crate) fn note(&self, method: Method) {
        let mut known = self.0.lock();
        let is_new = known
            .get(&method.layout)
            .is_none_or(|known| known.stage == 0);
        if is_new {
            known.insert(method.layout, method);
        }
    }
}

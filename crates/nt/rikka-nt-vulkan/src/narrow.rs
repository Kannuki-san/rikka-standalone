use std::collections::HashMap;

use rikka_nt_kernel::subsystem::{Conversion, allocate_static};
use rikka_nt_vulkan_registry::{Command, Objects};
use rikka_sync::Mutex;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Handles;

#[derive(Debug, Default)]
struct Places {
    known: HashMap<u64, u32>,
    free: Vec<u32>,
}

static PLACES: Mutex<Option<Places>> = Mutex::new(None);

impl Places {
    fn take(&mut self) -> Option<u32> {
        const COUNT: usize = 8192;
        if self.free.is_empty() {
            let start = allocate_static(&[0; COUNT])
                .inspect_err(|status| tracing::error!(%status, "no room for handles of Vulkan"))
                .ok()?;
            let places = (0..COUNT)
                .rev()
                .map(|index| start as u32 + index as u32 * 8);
            self.free.extend(places);
        }
        self.free.pop()
    }
}

impl Objects for Handles {
    fn wide(&self, narrow: u32) -> u64 {
        if narrow == 0 {
            return 0;
        }
        unsafe { (narrow as usize as *const u64).read() }
    }

    fn narrow(&self, wide: u64) -> u32 {
        if wide == 0 {
            return 0;
        }
        let mut places = PLACES.lock();
        let places = places.get_or_insert_default();
        if let Some(known) = places.known.get(&wide) {
            return *known;
        }
        let Some(place) = places.take() else {
            return 0;
        };
        unsafe { (place as usize as *mut u64).write(wide) };
        places.known.insert(wide, place);
        place
    }
}

#[derive(Debug)]
pub(crate) struct Converted(pub(crate) &'static Command);

impl Conversion for Converted {
    fn call(&self, arguments: &[u64], function: &dyn Fn(&[u64]) -> u64) -> u64 {
        unsafe { self.0.call(arguments, &Handles, function) }
    }
}

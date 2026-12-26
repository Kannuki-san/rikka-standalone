use std::sync::Arc;

use rikka_nt_abi::NtStatus;
use rikka_nt_shared::Mutex;

use super::shown::{PartKind, ShownPart};
use super::table::{Gdi, GdiObject, Owner};
use crate::geometry::{Rect, Region};

mod part {
    pub(super) const FLAGS: usize = 0x00;
    pub(super) const COMPLEXITY: usize = 0x04;
    pub(super) const BOUNDS: usize = 0x08;
}

const IS_VALID: u32 = 0x10;
const IS_CHANGED: u32 = 0x20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum Complexity {
    Error = 0,
    Empty = 1,
    Simple = 2,
    Complex = 3,
}

impl From<&Region> for Complexity {
    fn from(region: &Region) -> Self {
        match region.parts().len() {
            0 => Self::Empty,
            1 => Self::Simple,
            _ => Self::Complex,
        }
    }
}

#[derive(Debug)]
pub(crate) struct RegionObject {
    region: Mutex<Region>,
    shown: Option<ShownPart>,
}

impl RegionObject {
    fn new(region: Region) -> Result<Self, NtStatus> {
        let object = Self {
            region: Mutex::default(),
            shown: Some(ShownPart::new(PartKind::Region)?),
        };
        object.set(region);
        Ok(object)
    }

    fn part(&self) -> Option<&ShownPart> {
        self.shown.as_ref().filter(|part| part.is_here())
    }

    pub(crate) fn get(&self) -> Region {
        let mut region = self.region.lock();
        if let Some(part) = self.part()
            && let Ok(Some(changed)) = Self::changed(part)
        {
            *region = changed;
        }
        region.clone()
    }

    fn changed(shown: &ShownPart) -> Result<Option<Region>, NtStatus> {
        let flags = shown.field::<u32>(part::FLAGS);
        let present = flags.read()?;
        if present & IS_CHANGED == 0 {
            return Ok(None);
        }
        flags.write(present & !IS_CHANGED)?;
        let is_simple = shown.field::<i32>(part::COMPLEXITY).read()? == Complexity::Simple as i32;
        let bounds: Rect = shown.field(part::BOUNDS).read()?;
        let changed = if is_simple {
            bounds.into()
        } else {
            Region::default()
        };
        Ok(Some(changed))
    }

    pub(crate) fn set(&self, region: Region) -> Complexity {
        let complexity = Complexity::from(&region);
        let mut own = self.region.lock();
        if let Some(part) = self.part()
            && let Err(status) = Self::show(part, &region, complexity)
        {
            tracing::warn!(%status, "failed to show region to program");
        }
        *own = region;
        complexity
    }

    fn show(shown: &ShownPart, region: &Region, complexity: Complexity) -> Result<(), NtStatus> {
        shown.field(part::COMPLEXITY).write(complexity as i32)?;
        shown.field(part::BOUNDS).write(region.bounds())?;
        shown.field(part::FLAGS).write(IS_VALID)
    }
}

impl Gdi {
    pub(crate) fn new_region(&self, region: Region) -> u32 {
        match RegionObject::new(region) {
            Ok(region) => {
                let address = region.part().map_or(0, ShownPart::address);
                self.insert(GdiObject::Region(Arc::new(region)), address)
            }
            Err(status) => {
                tracing::warn!(%status, "failed to make region");
                0
            }
        }
    }

    pub(crate) fn shared_region(&self) -> Option<(u32, Arc<RegionObject>)> {
        let region = Arc::new(RegionObject {
            region: Mutex::default(),
            shown: None,
        });
        let handle = self.enter(GdiObject::Region(region.clone()), 0, Owner::Everyone)?;
        Some((handle, region))
    }

    pub(crate) fn region(&self, handle: u32) -> Option<Arc<RegionObject>> {
        match self.get(handle)? {
            GdiObject::Region(region) => Some(region),
            _ => None,
        }
    }
}

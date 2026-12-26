use std::sync::Arc;

use super::Region;
use crate::objects::Object;

#[derive(Clone, Debug)]
pub(crate) struct Attached {
    pub(crate) object: Arc<Object>,
    pub(crate) access: u32,
}

#[derive(Debug, Default)]
pub(crate) struct Attachments {
    pub(crate) objects: Vec<Attached>,
    pub(crate) region: Option<Arc<Region>>,
}

impl Object {
    pub(crate) fn attached_kind(&self) -> u32 {
        const INVALID: u32 = 0x2;
        match self {
            Self::File(_) => 0x1,
            Self::Thread(_) => 0x4,
            Self::Semaphore(_) => 0x8,
            Self::Event(_) => 0x10,
            Self::Process(_) => 0x20,
            Self::Mutant(_) => 0x40,
            Self::Section(_) => 0x80,
            Self::Key(_) => 0x100,
            Self::Token(_) => 0x200,
            Self::Foreign(_) => 0x400,
            _ => INVALID,
        }
    }
}

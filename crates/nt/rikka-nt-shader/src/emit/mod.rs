pub(crate) mod interface;
pub(crate) mod memory;
mod modes;
pub(crate) mod roots;
pub(crate) mod textures;
pub(crate) mod values;

use std::collections::{BTreeMap, BTreeSet};

use crate::spirv::{Builder, Id};
use crate::{Adaptation, Interface, Processor, Stage, Tessellation};

pub use roots::{
    HANDLE_STEP_BITS, NOTE_WORDS, ROOT_WORDS, RangeKind, RootConstants, RootRange, RootSampler,
    RootView, Roots, sets,
};

pub(crate) struct Emitter<'a> {
    pub(crate) build: Builder,
    pub(crate) stage: Stage,
    pub(crate) interface: &'a Interface,
    pub(crate) adaptation: &'a Adaptation,
    processor: Processor,
    pub(crate) tessellation: Tessellation,
    pub(crate) ports: interface::Ports,
    heaps: BTreeMap<(Id, u32, u32, roots::Access), Id>,
    root_block: Option<Id>,
    record_block: Option<Id>,
    notes: Option<Id>,
    constants_block: Option<Id>,
    element_blocks: BTreeMap<u32, Id>,
    non_uniform: BTreeSet<Id>,
}

impl<'a> Emitter<'a> {
    pub(crate) fn new(
        stage: Stage,
        interface: &'a Interface,
        adaptation: &'a Adaptation,
        processor: Processor,
    ) -> Self {
        Self {
            build: Builder::new(processor),
            stage,
            interface,
            adaptation,
            processor,
            tessellation: Tessellation::default(),
            ports: interface::Ports::default(),
            heaps: BTreeMap::new(),
            root_block: None,
            record_block: None,
            notes: None,
            constants_block: None,
            element_blocks: BTreeMap::new(),
            non_uniform: BTreeSet::new(),
        }
    }
}

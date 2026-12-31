//! Decides where the planes of an imported dmabuf lie: at which offset of the buffer each memory
//! binding of the image begins, and at which offset of its binding each plane begins.
//!
//! Drivers may use the offsets of the planes without checking them: compression metadata placed
//! over the pixels it describes scrambles the picture instead of failing the import.

/// How the planes of an image are bound to memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Memory {
    /// One binding holds every plane.
    Shared,
    /// Each plane has a binding of its own.
    Disjoint,
}

/// Where the bindings of an image and the planes in them begin.
///
/// The offset of a plane's binding and the offset of the plane in it always add up to the
/// plane's offset in the buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// The offset in the buffer of each binding: one if shared, one for each plane if disjoint.
    pub bindings: Vec<u64>,
    /// The offset of each plane in its binding.
    pub planes: Vec<u64>,
}

impl Placement {
    /// Begins a binding where its plane begins, unless it holds several planes.
    #[must_use]
    pub fn at_planes(offsets: &[u32], memory: Memory) -> Self {
        match (memory, offsets) {
            (Memory::Disjoint, _) | (Memory::Shared, [_]) => Self {
                bindings: offsets.iter().copied().map(u64::from).collect(),
                planes: vec![0; offsets.len()],
            },
            (Memory::Shared, _) => Self::at_buffer_start(offsets, memory),
        }
    }

    /// Begins every binding where the buffer begins.
    #[must_use]
    pub fn at_buffer_start(offsets: &[u32], memory: Memory) -> Self {
        let bindings = match memory {
            Memory::Shared => 1,
            Memory::Disjoint => offsets.len(),
        };
        Self {
            bindings: vec![0; bindings],
            planes: offsets.iter().copied().map(u64::from).collect(),
        }
    }
}

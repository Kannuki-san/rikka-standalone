use std::cell::Cell;

const FLOOR: usize = 16 << 20;
const PER_SOURCE_BYTE: usize = 16;
const DRAWING_PER_MEMORY: usize = 32;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Cost {
    pub(crate) memory: usize,
    pub(crate) drawing: usize,
}

impl Cost {
    pub(crate) fn drawn_again(self) -> Cost {
        Cost { memory: 0, ..self }
    }
}

#[derive(Debug)]
pub(crate) struct Budget {
    left: Cell<Cost>,
}

impl Budget {
    pub(crate) fn for_source(length: usize) -> Budget {
        let memory = FLOOR.saturating_add(length.saturating_mul(PER_SOURCE_BYTE));
        Budget {
            left: Cell::new(Cost {
                memory,
                drawing: memory.saturating_mul(DRAWING_PER_MEMORY),
            }),
        }
    }

    pub(crate) fn left(&self) -> Cost {
        self.left.get()
    }

    pub(crate) fn since(&self, start: Cost) -> Cost {
        let left = self.left.get();
        Cost {
            memory: start.memory - left.memory,
            drawing: start.drawing - left.drawing,
        }
    }

    pub(crate) fn spend(&self, bytes: usize) -> bool {
        self.charge(Cost {
            memory: bytes,
            drawing: bytes,
        })
    }

    pub(crate) fn charge(&self, cost: Cost) -> bool {
        let left = self.left.get();
        self.left.set(Cost {
            memory: left.memory.saturating_sub(cost.memory),
            drawing: left.drawing.saturating_sub(cost.drawing),
        });
        cost.memory <= left.memory && cost.drawing <= left.drawing
    }
}

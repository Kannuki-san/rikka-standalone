use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use rikka_psd::{Group, Rect};

use crate::mask::Mask;

const MOST_BYTES: usize = 1 << 30;

#[derive(Default)]
pub(super) struct Shapes {
    held: RefCell<HashMap<(usize, Rect), Arc<Mask>>>,
    bytes: Cell<usize>,
    depth: Cell<usize>,
}

pub(super) struct Nested<'s>(&'s Shapes);

impl Drop for Nested<'_> {
    fn drop(&mut self) {
        let Nested(shapes) = self;
        shapes.depth.set(shapes.depth.get() - 1);
        if shapes.depth.get() == 0 {
            shapes.held.borrow_mut().clear();
            shapes.bytes.set(0);
        }
    }
}

impl Shapes {
    pub(super) fn nested(&self) -> Nested<'_> {
        self.depth.set(self.depth.get() + 1);
        Nested(self)
    }

    pub(super) fn get(&self, group: &Group, bounds: Rect) -> Option<Arc<Mask>> {
        self.held.borrow().get(&(place(group), bounds)).cloned()
    }

    pub(super) fn keep(&self, group: &Group, shape: Mask) -> Arc<Mask> {
        let bounds = shape.bounds;
        let shape = Arc::new(shape);
        let bytes = self.bytes.get() + size_of_val(shape.data.as_slice());
        if self.depth.get() > 1 && bytes <= MOST_BYTES {
            self.bytes.set(bytes);
            self.held
                .borrow_mut()
                .insert((place(group), bounds), Arc::clone(&shape));
        }
        shape
    }
}

fn place(group: &Group) -> usize {
    std::ptr::from_ref(group).addr()
}

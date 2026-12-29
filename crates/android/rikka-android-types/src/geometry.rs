use crate::codec::parcelables;
use crate::codecs::{Int, Items};

parcelables! {
    /// Rectangles, four numbers for each, that make a shape together.
    Region {
        sides: Items<Int>,
    }

    Point {
        x: Int,
        y: Int,
    }

    #[derive(PartialEq)]
    Rect {
        left: Int,
        top: Int,
        right: Int,
        bottom: Int,
    }
}

impl Rect {
    /// A rectangle that begins at the origin.
    #[must_use]
    pub fn of_size(width: i32, height: i32) -> Self {
        Self {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        }
    }

    #[must_use]
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    #[must_use]
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

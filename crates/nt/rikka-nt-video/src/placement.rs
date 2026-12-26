/// A turn to the right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Turn {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl Turn {
    /// The turn `D3D11_VIDEO_PROCESSOR_ROTATION` numbers so.
    #[must_use]
    pub const fn from_number(number: u32) -> Self {
        match number {
            1 => Self::Quarter,
            2 => Self::Half,
            3 => Self::ThreeQuarters,
            _ => Self::None,
        }
    }

    /// The turn and the mirrors after it that
    /// `D3D12_VIDEO_PROCESS_ORIENTATION` numbers so.
    #[must_use]
    pub const fn from_orientation(number: u32) -> (Self, [bool; 2]) {
        const ACROSS: [bool; 2] = [true, false];
        match number {
            1 => (Self::None, ACROSS),
            2 => (Self::Quarter, [false; 2]),
            3 => (Self::Quarter, ACROSS),
            4 => (Self::Half, [false; 2]),
            5 => (Self::None, [false, true]),
            6 => (Self::ThreeQuarters, [false; 2]),
            7 => (Self::ThreeQuarters, ACROSS),
            _ => (Self::None, [false; 2]),
        }
    }

    const fn is_sideways(self) -> bool {
        matches!(self, Self::Quarter | Self::ThreeQuarters)
    }
}

/// An area of a picture, turned and mirrored before it was cut out, and the
/// area of another it fills. Areas are left, upper, right and lower edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// How large the picture is before it is turned.
    pub size: [f32; 2],
    pub source: [f32; 4],
    pub target: [f32; 4],
    pub turn: Turn,
    /// Whether left and right, and upper and lower, change places.
    pub mirrors: [bool; 2],
}

impl Placement {
    /// How large a picture is once it is turned.
    #[must_use]
    pub const fn turned([width, height]: [f32; 2], turn: Turn) -> [f32; 2] {
        if turn.is_sideways() {
            [height, width]
        } else {
            [width, height]
        }
    }

    /// Where an area of the picture itself lies once that is turned and
    /// mirrored.
    #[must_use]
    pub fn area_of(size: [f32; 2], area: [f32; 4], turn: Turn, mirrors: [bool; 2]) -> [f32; 4] {
        let [width, height] = size;
        let [left, top, right, bottom] = area;
        let mut turned = match turn {
            Turn::None => area,
            Turn::Quarter => [height - bottom, left, height - top, right],
            Turn::Half => [width - right, height - bottom, width - left, height - top],
            Turn::ThreeQuarters => [top, width - right, bottom, width - left],
        };
        let sides = Self::turned(size, turn);
        for axis in [0, 1] {
            if mirrors[axis] {
                let (start, end) = (turned[axis], turned[axis + 2]);
                turned[axis] = sides[axis] - end;
                turned[axis + 2] = sides[axis] - start;
            }
        }
        turned
    }

    /// The way from places in the target to places in the picture: for each
    /// side what to multiply both by, and what to add.
    #[must_use]
    pub fn way(&self) -> [[f32; 3]; 2] {
        let turned = Self::turned(self.size, self.turn);
        let along = |axis: usize| {
            let (from, to) = (self.source[axis], self.source[axis + 2]);
            let (start, end) = (self.target[axis], self.target[axis + 2]);
            let scale = (to - from) / (end - start);
            let shift = from - start * scale;
            if self.mirrors[axis] {
                (-scale, turned[axis] - shift)
            } else {
                (scale, shift)
            }
        };
        let (x, y) = (along(0), along(1));
        let [width, height] = self.size;
        let ([across, right], [down, below]) = ([x.0, x.1], [y.0, y.1]);
        match self.turn {
            Turn::None => [[across, 0.0, right], [0.0, down, below]],
            Turn::Quarter => [[0.0, down, below], [-across, 0.0, height - right]],
            Turn::Half => [[-across, 0.0, width - right], [0.0, -down, height - below]],
            Turn::ThreeQuarters => [[0.0, -down, width - below], [across, 0.0, right]],
        }
    }

    /// The part of the picture that is seen, in places of the picture.
    #[must_use]
    pub fn seen(&self) -> [f32; 4] {
        let way = self.way();
        let [left, top, right, bottom] = self.target;
        let at = |x: f32, y: f32| way.map(|[a, b, c]| a * x + b * y + c);
        let ([a, b], [c, d]) = (at(left, top), at(right, bottom));
        let [width, height] = self.size;
        [
            a.min(c).max(0.0),
            b.min(d).max(0.0),
            a.max(c).min(width),
            b.max(d).min(height),
        ]
    }
}

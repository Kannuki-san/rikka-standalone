use super::Emitter;
use crate::spirv::capability;
use crate::{Error, Result};

const INVOCATIONS: u32 = 0;
const SPACING_EQUAL: u32 = 1;
const SPACING_EVEN: u32 = 2;
const SPACING_ODD: u32 = 3;
const CLOCKWISE: u32 = 4;
const COUNTER_CLOCKWISE: u32 = 5;
const EARLY_TESTS: u32 = 9;
const POINT_MODE: u32 = 10;
const LOCAL_SIZE: u32 = 17;
const INPUT_POINTS: u32 = 19;
const INPUT_LINES: u32 = 20;
const INPUT_LINES_ADJACENCY: u32 = 21;
const TRIANGLES: u32 = 22;
const INPUT_TRIANGLES_ADJACENCY: u32 = 23;
const QUADS: u32 = 24;
const ISOLINES: u32 = 25;
const OUTPUT_VERTICES: u32 = 26;
const OUTPUT_POINTS: u32 = 27;
const OUTPUT_LINE_STRIP: u32 = 28;
const OUTPUT_TRIANGLE_STRIP: u32 = 29;

const PIXEL_INTERLOCK_ORDERED: u32 = 5366;
const DERIVATIVES_IN_QUADS: u32 = 5289;
const DERIVATIVES_IN_LINES: u32 = 5290;

impl Emitter<'_> {
    pub(crate) fn keep_special_numbers(&mut self) {
        const KEEPS_SPECIAL_NUMBERS: u32 = 4461;
        if self.processor.keeps_special_numbers {
            self.build.capability(capability::SPECIAL_NUMBERS);
            self.build.mode(&[KEEPS_SPECIAL_NUMBERS, u32::BITS]);
        }
    }

    pub(crate) fn keep_order(&mut self) {
        self.build.capability(capability::PIXEL_INTERLOCK);
        self.build.mode(&[PIXEL_INTERLOCK_ORDERED]);
    }

    pub(crate) fn derive_in_group(&mut self, [x, y, _]: [u32; 3]) {
        let (needed, mode) = if x.is_multiple_of(2) && y.is_multiple_of(2) {
            (capability::DERIVATIVES_IN_QUADS, DERIVATIVES_IN_QUADS)
        } else {
            (capability::DERIVATIVES_IN_LINES, DERIVATIVES_IN_LINES)
        };
        self.build.capability(needed);
        self.build.mode(&[mode]);
    }

    pub(crate) fn test_early(&mut self) {
        self.build.mode(&[EARLY_TESTS]);
    }

    pub(crate) fn set_group(&mut self, [x, y, z]: [u32; 3]) {
        self.build.mode(&[LOCAL_SIZE, x, y, z]);
    }

    pub(crate) fn take_primitives(&mut self, primitive: u32) -> Result<()> {
        let (mode, points) = match primitive {
            1 => (INPUT_POINTS, 1),
            2 => (INPUT_LINES, 2),
            3 => (TRIANGLES, 3),
            6 => (INPUT_LINES_ADJACENCY, 4),
            7 => (INPUT_TRIANGLES_ADJACENCY, 6),
            kind => return Err(Error::Unsupported(format!("primitive {kind}"))),
        };
        self.build.mode(&[mode]);
        self.tessellation.input_points = points;
        Ok(())
    }

    pub(crate) fn make_primitives(&mut self, topology: u32) {
        self.build.mode(&[match topology {
            1 => OUTPUT_POINTS,
            2 | 3 => OUTPUT_LINE_STRIP,
            _ => OUTPUT_TRIANGLE_STRIP,
        }]);
    }

    pub(crate) fn limit_vertices(&mut self, most: u32) {
        self.build.mode(&[OUTPUT_VERTICES, most]);
    }

    pub(crate) fn run_often(&mut self, times: u32) {
        self.build.mode(&[INVOCATIONS, times]);
        self.ports.has_invocations = true;
    }

    pub(crate) fn set_domain(&mut self, domain: u32) {
        self.build.mode(&[match domain {
            1 => ISOLINES,
            2 => TRIANGLES,
            _ => QUADS,
        }]);
    }

    pub(crate) fn set_partitioning(&mut self, partitioning: u32) {
        self.build.mode(&[match partitioning {
            3 => SPACING_ODD,
            4 => SPACING_EVEN,
            _ => SPACING_EQUAL,
        }]);
    }

    pub(crate) fn set_tessellated(&mut self, primitive: u32) {
        let mode = match primitive {
            1 => POINT_MODE,
            3 => CLOCKWISE,
            4 => COUNTER_CLOCKWISE,
            _ => return,
        };
        self.build.mode(&[mode]);
    }
}

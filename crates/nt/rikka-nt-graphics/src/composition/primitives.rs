#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fill {
    pub(super) surface: usize,
    pub(super) way: [f32; 6],
    pub(super) bounds: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rectangle {
    pub(super) area: [f32; 4],
    pub(super) way: [f32; 6],
    pub(super) color: [f32; 4],
    pub(super) paint: Option<Fill>,
    pub(super) mask: Option<Fill>,
    pub(super) has_edge: [bool; 4],
}

const HEADER_LEN: usize = 60;
const BATCH_LEN: usize = 0x90;
const RECTANGLE_LEN: usize = 0x94;

#[derive(Clone, Copy)]
struct Words<'memory>(&'memory [u8]);

impl<'memory> Words<'memory> {
    fn from(self, offset: usize) -> Self {
        Self(self.0.get(offset..).unwrap_or_default())
    }

    fn word(self, offset: usize) -> u32 {
        let bytes = self.0.get(offset..offset + size_of::<u32>());
        bytes
            .and_then(|bytes| bytes.try_into().ok())
            .map_or(0, u32::from_le_bytes)
    }

    fn numbers<const LEN: usize>(self, offset: usize) -> [f32; LEN] {
        std::array::from_fn(|index| f32::from_bits(self.word(offset + index * size_of::<f32>())))
    }
}

fn rectangle(words: Words<'_>, paint: Option<usize>, mask: Option<usize>) -> Rectangle {
    const WAY: usize = 0x10;
    const EDGES: usize = 0x2c;
    const COLOR: usize = 0x30;
    const PAINT: usize = 0x40;
    const MASK: usize = 0x68;
    const BOUNDS: usize = 0x18;
    let fill = |surface: Option<usize>, at: usize| {
        surface.map(|surface| Fill {
            surface,
            way: words.numbers(at),
            bounds: words.numbers(at + BOUNDS),
        })
    };
    let [top, right, bottom, left] = words.word(EDGES).to_le_bytes().map(|edge| edge != 0);
    Rectangle {
        area: words.numbers(0),
        way: words.numbers(WAY),
        color: words.numbers(COLOR),
        paint: fill(paint, PAINT),
        mask: fill(mask, MASK),
        has_edge: [left, top, right, bottom],
    }
}

pub(super) fn read(memory: &[u8]) -> Vec<Rectangle> {
    const BATCHES_LEN: usize = 0x10;
    const HIDES: u32 = 0x20;
    const FLAGS: usize = 0x04;
    const START: usize = 0x10;
    const COUNT: usize = 0x14;
    const PAINT: usize = 0x28;
    const MASK: usize = 0x38;
    let memory = Words(memory);
    let batches = memory.from(HEADER_LEN);
    let batches_len = memory.word(BATCHES_LEN) as usize;
    let rectangles = batches.from(batches_len);
    let surface = |number: u32| (number != u32::MAX).then_some(number as usize);
    (0..batches_len / BATCH_LEN)
        .map(|index| batches.from(index * BATCH_LEN))
        .filter(|batch| batch.word(FLAGS) & HIDES == 0)
        .flat_map(|batch| {
            let (paint, mask) = (surface(batch.word(PAINT)), surface(batch.word(MASK)));
            let own = rectangles.from(batch.word(START) as usize);
            let count = (batch.word(COUNT) as usize).min(own.0.len() / RECTANGLE_LEN);
            (0..count).map(move |index| rectangle(own.from(index * RECTANGLE_LEN), paint, mask))
        })
        .collect()
}

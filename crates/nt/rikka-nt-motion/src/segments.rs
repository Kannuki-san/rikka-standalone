//! Numbers that change with time in the way of DirectComposition.
//!
//! An animation is a row of segments of 32 bytes, each of which is followed
//! from its start until the next one begins.

const TICKS_IN_SECOND: f64 = 1e7;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Course {
    Cubic([f32; 4]),
    Sine {
        middle: f32,
        height: f32,
        speed: f32,
        phase: f32,
    },
    Repeat(i64),
    Reverse,
    Hold,
    End(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    start: i64,
    course: Course,
}

impl Segment {
    const LEN: usize = 32;

    fn read(bytes: &[u8; Self::LEN]) -> Option<Self> {
        const CUBIC: u32 = 1;
        const SINE: u32 = 2;
        const REPEAT: u32 = 3;
        const END: u32 = 4;
        const REVERSE: u32 = 5;
        const HOLD: u32 = 6;
        let (words, _) = bytes.as_chunks::<4>();
        let word = |index: usize| u32::from_le_bytes(words[index]);
        let long = |index: usize| i64::from(word(index)) | i64::from(word(index + 1)) << 32;
        let numbers = [4, 5, 6, 7].map(|index| f32::from_bits(word(index)));
        let course = match word(0) {
            CUBIC => Course::Cubic(numbers),
            SINE => {
                let [middle, height, speed, phase] = numbers;
                Course::Sine {
                    middle,
                    height,
                    speed,
                    phase,
                }
            }
            REPEAT => Course::Repeat(long(4)),
            END => Course::End(numbers[0]),
            REVERSE => Course::Reverse,
            HOLD => Course::Hold,
            kind => {
                tracing::debug!(kind, "unknown course of animation");
                return None;
            }
        };
        Some(Self {
            start: long(2),
            course,
        })
    }

    pub fn read_all(bytes: &[u8]) -> Vec<Self> {
        let (segments, _) = bytes.as_chunks();
        segments.iter().filter_map(Self::read).collect()
    }
}

/// The value so many ticks after the begin, and whether it changes later.
pub fn value_at(segments: &[Segment], ticks: i64) -> (f32, bool) {
    let index = segments.partition_point(|segment| segment.start <= ticks);
    let Some(index) = index.checked_sub(1) else {
        return (0.0, !segments.is_empty());
    };
    let has_next = index + 1 < segments.len();
    let Segment { start, course } = segments[index];
    let time = ((ticks - start) as f64 / TICKS_IN_SECOND) as f32;
    match course {
        Course::Cubic([third, second, first, constant]) => {
            let value = ((third * time + second) * time + first) * time + constant;
            let is_still = [third, second, first] == [0.0; 3];
            (value, has_next || !is_still)
        }
        Course::Sine {
            middle,
            height,
            speed,
            phase,
        } => (middle + height * (speed * time + phase).sin(), true),
        Course::Repeat(len) if len > 0 && len <= start => {
            let again = start - len + (ticks - start) % len;
            (value_at(&segments[..index], again).0, true)
        }
        Course::Repeat(_) => (0.0, has_next),
        Course::Reverse => {
            let way_back = start - segments[0].start;
            let gone = ticks - start;
            let (value, _) = value_at(&segments[..index], start - gone.min(way_back));
            (value, has_next || gone < way_back)
        }
        Course::Hold => (value_at(&segments[..index], start).0, has_next),
        Course::End(value) => (value, has_next),
    }
}

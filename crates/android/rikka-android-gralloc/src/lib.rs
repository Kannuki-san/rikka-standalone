//! What the buffers of apps are like: the formats Android has names for, and
//! the numbers that travel with the memory of each buffer.

mod caches;

pub use crate::caches::write_back;

/// What Android calls the maker of this device in the names of its libraries.
pub const HARDWARE: &str = "rikka";

/// Pixels as Android names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelFormat(pub i32);

impl PixelFormat {
    pub const RGBA_8888: Self = Self(1);
    pub const RGBX_8888: Self = Self(2);
    pub const RGB_565: Self = Self(4);
    pub const BGRA_8888: Self = Self(5);
    pub const RGBA_FP16: Self = Self(0x16);
    pub const BLOB: Self = Self(0x21);
    pub const IMPLEMENTATION_DEFINED: Self = Self(0x22);
    pub const YCBCR_420_888: Self = Self(0x23);
    pub const RGBA_1010102: Self = Self(0x2b);
    pub const YCBCR_P010: Self = Self(0x36);
    pub const R_8: Self = Self(0x38);
    pub const YV12: Self = Self(0x3231_5659);

    /// The name Linux has for the same pixels.
    #[must_use]
    pub const fn fourcc(self) -> Option<u32> {
        Some(u32::from_le_bytes(*match self {
            Self::RGBA_8888 | Self::IMPLEMENTATION_DEFINED => b"AB24",
            Self::RGBX_8888 => b"XB24",
            Self::RGB_565 => b"RG16",
            Self::BGRA_8888 => b"AR24",
            Self::RGBA_FP16 => b"AB4H",
            Self::RGBA_1010102 => b"AB30",
            Self::YCBCR_420_888 => b"NV12",
            Self::YCBCR_P010 => b"P010",
            Self::YV12 => b"YV12",
            Self::R_8 | Self::BLOB => b"R8  ",
            _ => return None,
        }))
    }

    /// How many bytes a pixel takes in the first plane.
    #[must_use]
    pub const fn pixel_len(self) -> u32 {
        match self {
            Self::RGB_565 | Self::YCBCR_P010 => 2,
            Self::RGBA_FP16 => 8,
            Self::BLOB | Self::R_8 | Self::YCBCR_420_888 | Self::YV12 => 1,
            _ => 4,
        }
    }

    /// Whether luma and chroma lie in planes of their own.
    #[must_use]
    pub const fn is_split(self) -> bool {
        matches!(self, Self::YCBCR_420_888 | Self::YCBCR_P010 | Self::YV12)
    }

    /// Whether the pixels can be seen through.
    #[must_use]
    pub const fn has_alpha(self) -> bool {
        matches!(
            self,
            Self::RGBA_8888 | Self::BGRA_8888 | Self::RGBA_FP16 | Self::RGBA_1010102
        )
    }
}

impl PartialEq<i32> for PixelFormat {
    fn eq(&self, other: &i32) -> bool {
        self.0 == *other
    }
}

/// What apps say they will do with a buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferUsage(pub u64);

impl BufferUsage {
    const READ_MASK: u64 = 0xf;
    const WRITE_MASK: u64 = 0xf0;
    pub const READ_OFTEN: Self = Self(3);

    /// Whether the processor reads the buffer.
    #[must_use]
    pub const fn is_read(self) -> bool {
        self.0 & Self::READ_MASK != 0
    }

    /// Whether the processor writes the buffer.
    #[must_use]
    pub const fn is_written(self) -> bool {
        self.0 & Self::WRITE_MASK != 0
    }

    /// Whether the processor touches the buffer.
    #[must_use]
    pub const fn is_mapped(self) -> bool {
        self.is_read() || self.is_written()
    }
}

const MAGIC: i32 = i32::from_be_bytes(*b"rikk");
const MOST_PLANES: usize = 4;

/// How many files a buffer has: its memory, and what is noted about it.
pub const FILE_COUNT: usize = 2;
/// How many numbers travel with a buffer.
pub const NUMBER_COUNT: usize = 24;
/// How long the memory is that notes about a buffer are kept in.
pub const NOTES_LEN: usize = 4096;

/// The numbers that travel with a buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Description {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub format: i32,
    pub fourcc: u32,
    pub usage: u64,
    pub modifier: u64,
    pub identity: u64,
    pub len: u64,
    pub plane_count: u32,
    /// The offset and the stride of each plane.
    pub planes: [(u32, u32); MOST_PLANES],
    /// Whether devices reach the memory without looking into the caches of the
    /// processor.
    pub is_uncached_by_devices: bool,
}

impl Description {
    /// Reads the numbers, or nothing if somebody else made the buffer.
    #[must_use]
    pub fn read(numbers: &[i32]) -> Option<Self> {
        let numbers: &[i32; NUMBER_COUNT] = numbers.first_chunk()?;
        let [magic, rest @ ..] = numbers;
        if *magic != MAGIC {
            return None;
        }
        let word = |at: usize| rest[at] as u32;
        let long = |at: usize| u64::from(word(at)) | u64::from(word(at + 1)) << 32;
        let mut planes = [(0, 0); MOST_PLANES];
        for (index, plane) in planes.iter_mut().enumerate() {
            *plane = (word(14 + index * 2), word(15 + index * 2));
        }
        Some(Self {
            width: word(0),
            height: word(1),
            layers: word(2),
            format: rest[3],
            fourcc: word(4),
            usage: long(5),
            modifier: long(7),
            identity: long(9),
            len: long(11),
            plane_count: word(13).min(MOST_PLANES as u32),
            planes,
            is_uncached_by_devices: word(14 + 2 * MOST_PLANES) != 0,
        })
    }

    #[must_use]
    pub fn write(&self) -> [i32; NUMBER_COUNT] {
        let mut numbers = [0; NUMBER_COUNT];
        numbers[0] = MAGIC;
        let split = |value: u64| [value as i32, (value >> 32) as i32];
        let [usage, modifier, identity, len] =
            [self.usage, self.modifier, self.identity, self.len].map(split);
        let first = [
            self.width as i32,
            self.height as i32,
            self.layers as i32,
            self.format,
            self.fourcc as i32,
        ];
        numbers[1..6].copy_from_slice(&first);
        numbers[6..8].copy_from_slice(&usage);
        numbers[8..10].copy_from_slice(&modifier);
        numbers[10..12].copy_from_slice(&identity);
        numbers[12..14].copy_from_slice(&len);
        numbers[14] = self.plane_count as i32;
        for (index, (offset, stride)) in self.planes.iter().enumerate() {
            numbers[15 + index * 2] = *offset as i32;
            numbers[16 + index * 2] = *stride as i32;
        }
        numbers[15 + 2 * MOST_PLANES] = self.is_uncached_by_devices.into();
        numbers
    }

    /// How many pixels a row takes in memory.
    #[must_use]
    pub fn pixel_stride(&self) -> u32 {
        self.planes[0].1 / PixelFormat(self.format).pixel_len()
    }
}

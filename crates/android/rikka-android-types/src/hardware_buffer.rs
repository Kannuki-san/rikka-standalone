use rikka_android_binder::{Error, ParcelFile, Parcelable, Reader, Result, Writer};

const MAGIC: i32 = i32::from_be_bytes(*b"GB01");
const FORMAT_AT: usize = 4;
const IDENTITY_AT: usize = 7;
const HEADER_LEN: usize = 13;

/// An image in shared memory that programs pass along, laid out as its maker
/// wished.
#[derive(Clone, Debug)]
pub struct HardwareBuffer {
    words: Vec<i32>,
    files: Vec<ParcelFile>,
}

/// What anyone may know about an image.
#[derive(Clone, Copy, Debug)]
pub struct ImageShape {
    pub width: u32,
    pub height: u32,
    /// How many pixels a row takes in memory.
    pub stride: u32,
    pub format: i32,
    pub usage: u64,
}

impl HardwareBuffer {
    /// Describes an image of one layer, with what its maker notes about it.
    #[must_use]
    pub fn new(shape: ImageShape, identity: u64, numbers: &[i32], files: Vec<ParcelFile>) -> Self {
        let halves = |value: u64| [value as i32, (value >> 32) as i32];
        let [usage, high_usage] = halves(shape.usage);
        let [identity, high_identity] = halves(identity);
        let header: [i32; HEADER_LEN] = [
            MAGIC,
            shape.width as i32,
            shape.height as i32,
            shape.stride as i32,
            shape.format,
            1,
            usage,
            high_identity,
            identity,
            0,
            files.len() as i32,
            numbers.len() as i32,
            high_usage,
        ];
        Self {
            words: [&header, numbers].concat(),
            files,
        }
    }

    /// How its pixels are stored, as Android names it.
    #[must_use]
    pub fn format(&self) -> i32 {
        self.words[FORMAT_AT]
    }

    /// What tells it from all others.
    #[must_use]
    pub fn identity(&self) -> u64 {
        let word = |at: usize| u64::from(self.words[at] as u32);
        word(IDENTITY_AT) << 32 | word(IDENTITY_AT + 1)
    }

    /// What its maker noted about it.
    #[must_use]
    pub fn numbers(&self) -> &[i32] {
        &self.words[HEADER_LEN..]
    }

    /// The files of its maker, the first of which is its memory.
    #[must_use]
    pub fn files(&self) -> &[ParcelFile] {
        &self.files
    }

    /// Its memory alone.
    #[must_use]
    pub fn into_memory(self) -> Option<ParcelFile> {
        self.files.into_iter().next()
    }
}

impl Parcelable for HardwareBuffer {
    fn write(&self, parcel: &mut Writer) {
        let bytes: Vec<_> = self
            .words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        parcel.i32(bytes.len() as i32);
        parcel.i32(self.files.len() as i32);
        parcel.raw(&bytes);
        for ParcelFile(file) in &self.files {
            parcel.file(file);
        }
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        let len = parcel.len()?.ok_or(Error::Parcel)?;
        let count = parcel.len()?.ok_or(Error::Parcel)?;
        let (words, rest) = parcel.raw(len)?.as_chunks::<4>();
        let words: Vec<_> = words.iter().map(|word| i32::from_le_bytes(*word)).collect();
        if !rest.is_empty() || words.len() < HEADER_LEN || words[0] != MAGIC {
            return Err(Error::Parcel);
        }
        let files = (0..count).map(|_| parcel.file().map(ParcelFile));
        Ok(Self {
            words,
            files: files.collect::<Result<_>>()?,
        })
    }
}

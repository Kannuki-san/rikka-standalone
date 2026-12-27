use core::ops::Deref;

const LETTERS_OF_BYTES: usize = 256;
const LETTERS: usize = 1 << 16;
const UNKNOWN: char = char::REPLACEMENT_CHARACTER;

/// Up to a few letters that one letter of another writing became.
#[derive(Clone, Copy, Debug, Default)]
pub struct Few<T> {
    letters: [T; 8],
    len: usize,
}

impl<T: Copy> Few<T> {
    fn push(&mut self, letters: &[T]) {
        let rest = &mut self.letters[self.len..];
        rest[..letters.len()].copy_from_slice(letters);
        self.len += letters.len();
    }
}

impl<T> Deref for Few<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.letters[..self.len]
    }
}

#[derive(Clone, Copy, Debug)]
struct Tables<'a> {
    unknown: u16,
    wide: &'a [u16],
    pairs: Option<&'a [u16]>,
    narrow: &'a [u16],
}

/// How a code page of Windows writes letters: by the tables of its `.nls` file,
/// or as UTF-8.
#[derive(Clone, Copy, Debug)]
pub struct CodePage<'a> {
    number: u16,
    tables: Option<Tables<'a>>,
}

impl<'a> CodePage<'a> {
    /// The code page that needs no tables.
    pub const UTF8: Self = Self {
        number: 65001,
        tables: None,
    };

    /// Reads the words of an `.nls` file.
    #[must_use]
    pub fn of(words: &'a [u16]) -> Option<Self> {
        const NUMBER: usize = 1;
        const UNKNOWN_WIDE: usize = 4;
        let head_len = usize::from(*words.first()?);
        let number = *words.get(NUMBER)?;
        if number == Self::UTF8.number {
            return Some(Self::UTF8);
        }
        let tables = words.get(head_len..)?;
        let (&narrow_at, tables) = tables.split_first()?;
        let (wide, rest) = tables.split_at_checked(LETTERS_OF_BYTES)?;
        let (&has_glyphs, rest) = rest.split_first()?;
        let rest = if has_glyphs == 0 {
            rest
        } else {
            rest.get(LETTERS_OF_BYTES..)?
        };
        let (&ranges, pairs) = rest.split_first()?;
        let pairs = (ranges != 0).then_some(pairs);
        let narrow = tables.get(usize::from(narrow_at)..)?;
        let narrow_len = if pairs.is_some() {
            LETTERS
        } else {
            LETTERS / 2
        };
        Some(Self {
            number,
            tables: Some(Tables {
                unknown: *words.get(UNKNOWN_WIDE)?,
                wide,
                pairs,
                narrow: narrow.get(..narrow_len)?,
            }),
        })
    }

    /// The number of the code page.
    #[must_use]
    pub const fn number(&self) -> u16 {
        self.number
    }

    /// For each byte where the letters begin that it leads to, in a code page
    /// whose letters are up to two bytes.
    #[must_use]
    pub fn leads(&self) -> Option<&'a [u16]> {
        self.tables.as_ref()?.pairs?.get(..LETTERS_OF_BYTES)
    }

    /// Begins to write wide letters in the code page.
    #[must_use]
    pub const fn narrower(&self) -> Narrower<'a> {
        Narrower {
            page: *self,
            high: None,
        }
    }

    /// Begins to read letters of the code page.
    #[must_use]
    pub const fn widener(&self) -> Widener<'a> {
        Widener {
            page: *self,
            begun: [0; 4],
            len: 0,
        }
    }
}

/// Writes wide letters in a code page, one after the other.
#[derive(Clone, Copy, Debug)]
pub struct Narrower<'a> {
    page: CodePage<'a>,
    high: Option<u16>,
}

impl Narrower<'_> {
    /// What a letter is in the code page. Half of a pair becomes nothing until
    /// the other half comes.
    pub fn next(&mut self, letter: u16) -> Few<u8> {
        let mut written = Few::default();
        let Some(tables) = &self.page.tables else {
            self.next_in_utf8(letter, &mut written);
            return written;
        };
        let letter = usize::from(letter);
        if tables.pairs.is_some() {
            match tables.narrow[letter].to_be_bytes() {
                [0, single] => written.push(&[single]),
                pair => written.push(&pair),
            }
        } else {
            let pair = tables.narrow[letter / 2].to_le_bytes();
            written.push(&[pair[letter % 2]]);
        }
        written
    }

    /// What is left when no more letters come.
    pub fn finish(&mut self) -> Few<u8> {
        let mut written = Few::default();
        if self.high.take().is_some() {
            Self::write(UNKNOWN, &mut written);
        }
        written
    }

    fn write(letter: char, to: &mut Few<u8>) {
        to.push(letter.encode_utf8(&mut [0; 4]).as_bytes());
    }

    fn next_in_utf8(&mut self, letter: u16, to: &mut Few<u8>) {
        const HIGH: core::ops::RangeInclusive<u16> = 0xd800..=0xdbff;
        let high = self.high.take();
        if let Some(high) = high {
            let mut pair = char::decode_utf16([high, letter]);
            if let Some(Ok(letter)) = pair.next() {
                return Self::write(letter, to);
            }
            Self::write(UNKNOWN, to);
        }
        if HIGH.contains(&letter) {
            self.high = Some(letter);
        } else {
            let letter = char::from_u32(letter.into());
            Self::write(letter.unwrap_or(UNKNOWN), to);
        }
    }
}

/// Reads letters of a code page, byte by byte.
#[derive(Clone, Copy, Debug)]
pub struct Widener<'a> {
    page: CodePage<'a>,
    begun: [u8; 4],
    len: usize,
}

impl Widener<'_> {
    /// The wide letters that a byte completes.
    pub fn next(&mut self, byte: u8) -> Few<u16> {
        let mut read = Few::default();
        let Some(tables) = &self.page.tables else {
            self.next_in_utf8(byte, &mut read);
            return read;
        };
        let leads_at = |byte: u8| tables.pairs.map_or(0, |pairs| pairs[usize::from(byte)]);
        if self.len != 0 {
            self.len = 0;
            let at = usize::from(leads_at(self.begun[0])) + usize::from(byte);
            let letter = tables.pairs.and_then(|pairs| pairs.get(at).copied());
            read.push(&[letter.unwrap_or(tables.unknown)]);
        } else if leads_at(byte) != 0 {
            self.begun[0] = byte;
            self.len = 1;
        } else {
            read.push(&[tables.wide[usize::from(byte)]]);
        }
        read
    }

    /// What is left when no more bytes come.
    pub fn finish(&mut self) -> Few<u16> {
        let mut read = Few::default();
        if self.len != 0 {
            self.len = 0;
            let unknown = self.page.tables.map(|tables| tables.unknown);
            read.push(&[unknown.unwrap_or(UNKNOWN as u16)]);
        }
        read
    }

    fn next_in_utf8(&mut self, byte: u8, to: &mut Few<u16>) {
        self.begun[self.len] = byte;
        self.len += 1;
        match core::str::from_utf8(&self.begun[..self.len]) {
            Ok(text) => {
                for letter in text.chars() {
                    to.push(letter.encode_utf16(&mut [0; 2]));
                }
                self.len = 0;
            }
            Err(error) if error.error_len().is_none() => {}
            Err(_) => {
                let had_begun = self.len > 1;
                self.len = 0;
                to.push(&[UNKNOWN as u16]);
                if had_begun {
                    self.next_in_utf8(byte, to);
                }
            }
        }
    }
}

/// Which letters are the capitals of which, by the table of `l_intl.nls`.
#[derive(Clone, Copy, Debug)]
pub struct Capitals<'a> {
    upper: &'a [u16],
    lower: &'a [u16],
}

impl<'a> Capitals<'a> {
    /// Reads the words of the file.
    #[must_use]
    pub fn of(words: &'a [u16]) -> Option<Self> {
        const LEN_AT: usize = 1;
        let len = usize::from(*words.get(LEN_AT)?);
        let (upper, lower) = words.get(LEN_AT..)?.split_at_checked(len)?;
        Some(Self {
            upper: upper.get(1..)?,
            lower: lower.get(1..)?,
        })
    }

    fn change(table: &[u16], letter: u16) -> u16 {
        const HALF: u16 = 0xf;
        let look = |at: u16| table.get(usize::from(at)).copied();
        let middle = look(letter >> 8);
        let last = middle.and_then(|middle| look(middle.wrapping_add(letter >> 4 & HALF)));
        let change = last.and_then(|last| look(last.wrapping_add(letter & HALF)));
        letter.wrapping_add(change.unwrap_or(0))
    }

    /// The capital of a letter, or the letter itself.
    #[must_use]
    pub fn upper(&self, letter: u16) -> u16 {
        Self::change(self.upper, letter)
    }

    /// The small letter of a letter, or the letter itself.
    #[must_use]
    pub fn lower(&self, letter: u16) -> u16 {
        Self::change(self.lower, letter)
    }
}

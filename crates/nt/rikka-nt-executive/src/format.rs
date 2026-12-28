use core::ptr;

/// What a written text is made of: a byte of the code page, or a wide letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Byte(u8),
    Wide(u16),
}

/// A letter of a text: a byte, or two of them.
pub trait Letter: Copy {
    const IS_WIDE: bool;

    fn code(self) -> u16;

    fn unit(self) -> Unit;
}

impl Letter for u8 {
    const IS_WIDE: bool = false;

    fn code(self) -> u16 {
        self.into()
    }

    fn unit(self) -> Unit {
        Unit::Byte(self)
    }
}

impl Letter for u16 {
    const IS_WIDE: bool = true;

    fn code(self) -> u16 {
        self
    }

    fn unit(self) -> Unit {
        Unit::Wide(self)
    }
}

const MOST_DIGITS: usize = 24;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Size {
    #[default]
    Natural,
    Byte,
    Short,
    Long,
    Word,
}

#[derive(Clone, Copy, Default)]
struct Wish {
    goes_left: bool,
    has_zeros: bool,
    has_plus: bool,
    has_space: bool,
    has_prefix: bool,
    width: usize,
    precision: Option<usize>,
    size: Size,
}

struct Reader<L> {
    at: *const L,
}

impl<L: Letter> Reader<L> {
    unsafe fn peek(&self) -> u8 {
        let code = unsafe { self.at.read() }.code();
        u8::try_from(code).unwrap_or(u8::MAX)
    }

    unsafe fn accept(&mut self, letter: u8) -> bool {
        unsafe {
            let is_it = self.peek() == letter;
            if is_it {
                self.at = self.at.add(1);
            }
            is_it
        }
    }

    unsafe fn accept_all(&mut self, letters: &[u8]) -> bool {
        let start = self.at;
        for &letter in letters {
            if !unsafe { self.accept(letter) } {
                self.at = start;
                return false;
            }
        }
        true
    }

    unsafe fn number(&mut self) -> Option<usize> {
        let mut number = None;
        while let digit @ b'0'..=b'9' = unsafe { self.peek() } {
            let digit = usize::from(digit - b'0');
            number = Some(
                number
                    .unwrap_or(0_usize)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
            self.at = unsafe { self.at.add(1) };
        }
        number
    }
}

struct Arguments {
    at: *const u64,
}

impl Arguments {
    unsafe fn next(&mut self) -> u64 {
        unsafe {
            let value = self.at.read();
            self.at = self.at.add(1);
            value
        }
    }
}

struct Writer<'a> {
    out: &'a mut dyn FnMut(Unit),
}

impl Writer<'_> {
    fn repeat(&mut self, letter: u8, count: usize) {
        for _ in 0..count {
            (self.out)(Unit::Byte(letter));
        }
    }

    unsafe fn text<L: Letter>(&mut self, text: *const L, known_len: Option<usize>, wish: Wish) {
        const NOTHING: &[u8] = b"(null)";
        if text.is_null() {
            return unsafe { self.text(NOTHING.as_ptr(), Some(NOTHING.len()), wish) };
        }
        let limit = wish.precision.unwrap_or(usize::MAX);
        let limit = known_len.map_or(limit, |len| len.min(limit));
        let is_end = |at: usize| {
            at >= limit || known_len.is_none() && unsafe { text.add(at).read() }.code() == 0
        };
        let mut len = 0;
        while !is_end(len) {
            len += 1;
        }
        let missing = wish.width.saturating_sub(len);
        if !wish.goes_left {
            self.repeat(b' ', missing);
        }
        for at in 0..len {
            (self.out)(unsafe { text.add(at).read() }.unit());
        }
        if wish.goes_left {
            self.repeat(b' ', missing);
        }
    }

    fn number(&mut self, value: u64, base: u64, is_upper: bool, sign: &[u8], wish: Wish) {
        let digits: &[u8; 16] = if is_upper {
            b"0123456789ABCDEF"
        } else {
            b"0123456789abcdef"
        };
        let mut text = [0; MOST_DIGITS];
        let mut from = MOST_DIGITS;
        let mut rest = value;
        while rest != 0 || from == MOST_DIGITS && wish.precision != Some(0) {
            from -= 1;
            text[from] = digits[(rest % base) as usize];
            rest /= base;
        }
        let len = MOST_DIGITS - from;
        let mut zeros = wish.precision.unwrap_or(0).saturating_sub(len);
        let mut missing = wish.width.saturating_sub(sign.len() + zeros + len);
        if wish.has_zeros && !wish.goes_left && wish.precision.is_none() {
            zeros += missing;
            missing = 0;
        }
        if !wish.goes_left {
            self.repeat(b' ', missing);
        }
        for &letter in sign {
            (self.out)(Unit::Byte(letter));
        }
        self.repeat(b'0', zeros);
        for &digit in &text[from..] {
            (self.out)(Unit::Byte(digit));
        }
        if wish.goes_left {
            self.repeat(b' ', missing);
        }
    }
}

#[repr(C)]
struct CountedText {
    len: u16,
    room: u16,
    letters: *const u8,
}

unsafe fn read_wish<L: Letter>(format: &mut Reader<L>, arguments: &mut Arguments) -> Wish {
    let mut wish = Wish::default();
    unsafe {
        loop {
            match format.peek() {
                b'-' => wish.goes_left = true,
                b'0' => wish.has_zeros = true,
                b'+' => wish.has_plus = true,
                b' ' => wish.has_space = true,
                b'#' => wish.has_prefix = true,
                _ => break,
            }
            format.at = format.at.add(1);
        }
        if format.accept(b'*') {
            let width = arguments.next() as i32;
            wish.goes_left |= width < 0;
            wish.width = width.unsigned_abs() as usize;
        } else {
            wish.width = format.number().unwrap_or(0);
        }
        if format.accept(b'.') {
            wish.precision = if format.accept(b'*') {
                usize::try_from(arguments.next() as i32).ok()
            } else {
                Some(format.number().unwrap_or(0))
            };
        }
        let sizes: [(&[u8], Size); 11] = [
            (b"I64", Size::Word),
            (b"I32", Size::Natural),
            (b"I", Size::Word),
            (b"ll", Size::Word),
            (b"l", Size::Long),
            (b"w", Size::Long),
            (b"hh", Size::Byte),
            (b"h", Size::Short),
            (b"z", Size::Word),
            (b"t", Size::Word),
            (b"j", Size::Word),
        ];
        let size = sizes.iter().find(|(name, _)| format.accept_all(name));
        wish.size = size.map_or(Size::Natural, |&(_, size)| size);
    }
    wish
}

fn signed(value: u64, size: Size) -> i64 {
    match size {
        Size::Word => value as i64,
        Size::Short => (value as i16).into(),
        Size::Byte => (value as i8).into(),
        Size::Natural | Size::Long => (value as i32).into(),
    }
}

fn unsigned(value: u64, size: Size) -> u64 {
    match size {
        Size::Word => value,
        Size::Short => (value as u16).into(),
        Size::Byte => (value as u8).into(),
        Size::Natural | Size::Long => (value as u32).into(),
    }
}

/// Writes a text the way `printf` of the kernel does, letter by letter. What
/// it does not know is written as it stands.
///
/// # Safety
///
/// The format must end with zero, and the arguments must be as many and of the
/// kinds it tells, each in eight bytes.
pub unsafe fn format<L: Letter>(
    format: *const L,
    arguments: *const u64,
    out: &mut dyn FnMut(Unit),
) {
    let mut reader = Reader { at: format };
    let mut arguments = Arguments { at: arguments };
    let mut writer = Writer { out };
    loop {
        let read = unsafe { reader.at.read() };
        let letter = read.code();
        if letter == 0 {
            return;
        }
        reader.at = unsafe { reader.at.add(1) };
        if letter != u16::from(b'%') {
            (writer.out)(read.unit());
            continue;
        }
        let start = reader.at;
        let wish = unsafe { read_wish(&mut reader, &mut arguments) };
        let kind = unsafe { reader.peek() };
        if kind == 0 {
            return;
        }
        reader.at = unsafe { reader.at.add(1) };
        let is_wide = match (wish.size, kind) {
            (Size::Long, _) => true,
            (Size::Short, _) => false,
            (_, b'S' | b'C') => !L::IS_WIDE,
            _ => L::IS_WIDE,
        };
        unsafe {
            match kind {
                b'd' | b'i' => {
                    let value = signed(arguments.next(), wish.size);
                    let sign: &[u8] = match value {
                        ..0 => b"-",
                        _ if wish.has_plus => b"+",
                        _ if wish.has_space => b" ",
                        _ => b"",
                    };
                    writer.number(value.unsigned_abs(), 10, false, sign, wish);
                }
                b'u' | b'o' | b'x' | b'X' => {
                    let value = unsigned(arguments.next(), wish.size);
                    let (base, prefix): (_, &[u8]) = match kind {
                        b'u' => (10, b""),
                        b'o' => (8, b"0"),
                        b'x' => (16, b"0x"),
                        _ => (16, b"0X"),
                    };
                    let has_prefix = wish.has_prefix && value != 0;
                    let prefix = if has_prefix { prefix } else { b"" };
                    writer.number(value, base, kind == b'X', prefix, wish);
                }
                b'p' => {
                    let wish = Wish {
                        precision: Some(16),
                        ..wish
                    };
                    writer.number(arguments.next(), 16, true, b"", wish);
                }
                b'c' | b'C' => {
                    let letter = arguments.next();
                    if is_wide {
                        writer.text(&raw const letter as *const u16, Some(1), wish);
                    } else {
                        writer.text(&raw const letter as *const u8, Some(1), wish);
                    }
                }
                b's' | b'S' => {
                    let text = arguments.next();
                    if is_wide {
                        writer.text(text as *const u16, None, wish);
                    } else {
                        writer.text(text as *const u8, None, wish);
                    }
                }
                b'Z' => {
                    let text = arguments.next() as *const CountedText;
                    let is_wide = wish.size == Size::Long;
                    if text.is_null() {
                        writer.text(ptr::null::<u8>(), None, wish);
                        continue;
                    }
                    let CountedText { len, letters, .. } = text.read();
                    let len = usize::from(len);
                    if is_wide {
                        writer.text(letters.cast::<u16>(), Some(len / 2), wish);
                    } else {
                        writer.text(letters, Some(len), wish);
                    }
                }
                b'%' => (writer.out)(Unit::Byte(b'%')),
                _ => {
                    (writer.out)(Unit::Byte(b'%'));
                    reader.at = start;
                }
            }
        }
    }
}

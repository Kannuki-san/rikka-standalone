use rikka_encoding::{from_utf16_bytes_lossy, to_utf16_bytes};
use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::{User, copy_in, copy_out};

use super::block::Block;
use super::shape::{self, Shape, Structure, callback};
use super::{Message, WM_GETTEXT, bytes_of};
use crate::geometry::Rect;
use crate::position::WindowPosition;
use crate::text::{from_ansi, read_terminated, to_ansi, to_ansi_within, write_terminated};

const RECT_LEN: usize = size_of::<Rect>();
const CREATION_LEN: usize = 0x50;
const CREATION_NAMES: [usize; 2] = [0x38, 0x40];
const CHILD_CREATION_LEN: usize = 0x38;
const CHILD_CREATION_NAMES: [usize; 2] = [0x00, 0x08];
const DATA_LIMIT: usize = 0x1000_0000;
const TEXT_LIMIT: usize = 0x1_0000;
const LIST_TEXT_LIMIT: usize = 0x1000;
const HAS_DEVICE: u64 = 0x8000;
const DEVICE_LIMIT: usize = 0x1_0000;

#[derive(Clone, Copy, Debug)]
pub(super) struct Call {
    pub(super) window: u64,
    pub(super) procedure: u64,
    pub(super) dispatcher: u64,
    pub(super) is_ansi: bool,
}

#[derive(Clone, Debug)]
enum Payload {
    Nothing,
    Structure(Structure, Vec<u8>),
    Creation([u8; CREATION_LEN], [Option<String>; 2]),
    ChildCreation([u8; CHILD_CREATION_LEN], [Option<String>; 2]),
    Frame(Vec<Rect>, WindowPosition),
    Text { callback: u32, text: String },
    TextOut(usize, String),
    LineOut(u16, String),
    Data { kind: u64, len: u32, bytes: Vec<u8> },
    Device(Vec<u8>),
    DialogCode(Option<Message>),
    NumbersOut([u32; 2]),
    NumberOut(u32),
    RectOut(Rect),
    Integers(Vec<u8>),
    IntegersOut(Vec<u8>),
}

#[derive(Clone, Debug)]
pub(crate) struct Parcel {
    pub(crate) number: u32,
    pub(crate) wide: u64,
    pub(crate) long: u64,
    is_ansi: bool,
    payload: Payload,
}

fn copied<const N: usize>(at: u64) -> Result<[u8; N], NtStatus> {
    let mut bytes = [0; N];
    copy_in(at, &mut bytes)?;
    Ok(bytes)
}

fn copied_len(at: u64, len: usize) -> Result<Vec<u8>, NtStatus> {
    let mut bytes = vec![0; len];
    copy_in(at, &mut bytes)?;
    Ok(bytes)
}

fn word_at(bytes: &[u8], at: usize) -> u64 {
    bytes[at..]
        .first_chunk()
        .map_or(0, |word| u64::from_le_bytes(*word))
}

fn value_of<T: Plain + Copy>(bytes: &[u8]) -> Option<T> {
    (bytes.len() >= size_of::<T>()).then(|| unsafe { bytes.as_ptr().cast::<T>().read_unaligned() })
}

fn names(bytes: &[u8], fields: [usize; 2], is_ansi: bool) -> Result<[Option<String>; 2], NtStatus> {
    const FIRST_ADDRESS: u64 = 0x1_0000;
    let mut names = [None, None];
    for (name, field) in names.iter_mut().zip(fields) {
        let at = word_at(bytes, field);
        if at >= FIRST_ADDRESS {
            *name = Some(read_terminated(at, is_ansi)?);
        }
    }
    Ok(names)
}

fn letter_len(is_ansi: bool) -> usize {
    if is_ansi { 1 } else { 2 }
}

fn encoded(text: &str, is_ansi: bool) -> Vec<u8> {
    let mut bytes = if is_ansi {
        to_ansi(text)
    } else {
        to_utf16_bytes(text)
    };
    bytes.extend([0, 0]);
    bytes
}

fn decoded(bytes: &[u8], is_ansi: bool) -> String {
    if is_ansi {
        return from_ansi(bytes);
    }
    from_utf16_bytes_lossy(bytes)
}

fn converted_letter(letter: u64, from_ansi_program: bool, leads_high: bool) -> u64 {
    let ordered = |pair: u16| {
        if leads_high && pair > 0xff {
            pair.swap_bytes()
        } else {
            pair
        }
    };
    if from_ansi_program {
        let bytes = ordered(letter as u16).to_le_bytes();
        let len = if bytes[1] == 0 { 1 } else { 2 };
        let letter = from_ansi(&bytes[..len]);
        letter.encode_utf16().next().map_or(0, u64::from)
    } else {
        let letter = String::from_utf16_lossy(&[letter as u16]);
        let bytes = to_ansi(&letter).into_iter().rev();
        ordered(bytes.fold(0, |pair, byte| pair << 8 | u16::from(byte))).into()
    }
}

impl Parcel {
    pub(crate) fn words(number: u32, wide: u64, long: u64) -> Self {
        Self {
            number,
            wide,
            long,
            is_ansi: false,
            payload: Payload::Nothing,
        }
    }

    pub(crate) fn structure<T: Plain>(number: u32, wide: u64, value: &T) -> Self {
        let bytes = bytes_of(value);
        let payload = match shape::of(number, 0) {
            Shape::Structure(shape) => {
                debug_assert_eq!(shape.len, bytes.len());
                Payload::Structure(shape, bytes)
            }
            _ => Payload::Nothing,
        };
        Self {
            payload,
            ..Self::words(number, wide, 0)
        }
    }

    pub(crate) fn of_device(number: u32, wide: u64, device: Vec<u8>) -> Self {
        Self {
            payload: Payload::Device(device),
            ..Self::words(number, wide, 0)
        }
    }

    pub(crate) fn into_structure<T: Plain + Copy>(self) -> Option<T> {
        match self.payload {
            Payload::Structure(_, bytes) => value_of(&bytes),
            _ => None,
        }
    }

    pub(crate) fn frame(rects: Vec<Rect>, position: Option<WindowPosition>) -> Self {
        Self {
            payload: Payload::Frame(rects, position.unwrap_or_default()),
            ..Self::words(super::WM_NCCALCSIZE, position.is_some().into(), 0)
        }
    }

    pub(crate) fn into_client(self) -> Option<Rect> {
        match self.payload {
            Payload::Frame(rects, _) => rects.first().copied(),
            _ => None,
        }
    }

    pub(crate) fn creation(
        number: u32,
        arguments: &impl Plain,
        title: Option<&str>,
        class: &str,
    ) -> Self {
        let names = [title.map(str::to_owned), Some(class.to_owned())];
        let mut bytes = [0; CREATION_LEN];
        bytes.copy_from_slice(&bytes_of(arguments));
        Self {
            payload: Payload::Creation(bytes, names),
            ..Self::words(number, 0, 0)
        }
    }

    pub(super) fn text_request(room: usize) -> Self {
        Self {
            payload: Payload::TextOut(room, String::new()),
            ..Self::words(WM_GETTEXT, room as u64, 0)
        }
    }

    pub(super) fn into_text(self) -> String {
        match self.payload {
            Payload::TextOut(_, text) | Payload::LineOut(_, text) => text,
            _ => String::new(),
        }
    }

    pub(super) fn capture(message: &Message, is_ansi: bool, style: u32, wants_ansi: bool) -> Self {
        let Message {
            number, wide, long, ..
        } = *message;
        let shape = shape::of(number, style);
        let mut parcel = Self {
            is_ansi,
            ..Self::words(number, wide, long)
        };
        match shape {
            Shape::Letter { leads_high } if is_ansi != wants_ansi => {
                parcel.wide = converted_letter(wide, is_ansi, leads_high);
            }
            _ => match parcel.payload_of(shape) {
                Ok(payload) => parcel.payload = payload,
                Err(status) => tracing::debug!(%status, number, "unreadable message"),
            },
        }
        parcel
    }

    fn payload_of(&self, shape: Shape) -> Result<Payload, NtStatus> {
        let Self {
            wide,
            long,
            is_ansi,
            ..
        } = *self;
        let count = (wide as usize).min(DATA_LIMIT / size_of::<u32>());
        if long == 0 && !matches!(shape, Shape::NumbersOut | Shape::NumberOut) {
            return Ok(Payload::Nothing);
        }
        Ok(match shape {
            Shape::Words | Shape::Letter { .. } | Shape::TextLen => Payload::Nothing,
            Shape::Structure(shape) => Payload::Structure(shape, copied_len(long, shape.len)?),
            Shape::Creation => {
                let bytes = copied(long)?;
                let names = names(&bytes, CREATION_NAMES, is_ansi)?;
                Payload::Creation(bytes, names)
            }
            Shape::ChildCreation => {
                let bytes = copied(long)?;
                let names = names(&bytes, CHILD_CREATION_NAMES, is_ansi)?;
                Payload::ChildCreation(bytes, names)
            }
            Shape::Frame if wide == 0 => {
                Payload::Frame(vec![User::new(long).read()?], WindowPosition::default())
            }
            Shape::Frame => {
                const POSITION_AT: u64 = 3 * RECT_LEN as u64;
                let rects: [Rect; 3] = User::new(long).read()?;
                let position: u64 = User::new(long + POSITION_AT).read()?;
                Payload::Frame(rects.to_vec(), User::new(position).read()?)
            }
            Shape::Text { callback } => Payload::Text {
                callback,
                text: read_terminated(long, is_ansi)?,
            },
            Shape::TextOut => {
                let room = if self.number == WM_GETTEXT {
                    (wide as usize).min(TEXT_LIMIT)
                } else {
                    LIST_TEXT_LIMIT
                };
                Payload::TextOut(room, String::new())
            }
            Shape::LineOut => Payload::LineOut(User::new(long).read()?, String::new()),
            Shape::Data => {
                let [kind, len, at]: [u64; 3] = User::new(long).read()?;
                let len = len as u32;
                Payload::Data {
                    kind,
                    len,
                    bytes: if at == 0 {
                        Vec::new()
                    } else {
                        copied_len(at, (len as usize).min(DATA_LIMIT))?
                    },
                }
            }
            Shape::Device if wide & HAS_DEVICE == 0 => Payload::Nothing,
            Shape::Device => {
                let len: u32 = User::new(long).read()?;
                Payload::Device(copied_len(long, (len as usize).min(DEVICE_LIMIT))?)
            }
            Shape::DialogCode => Payload::DialogCode(Some(User::new(long).read()?)),
            Shape::NumbersOut => Payload::NumbersOut([0; 2]),
            Shape::NumberOut => Payload::NumberOut(0),
            Shape::RectOut => Payload::RectOut(Rect::default()),
            Shape::Integers => Payload::Integers(copied_len(long, count * size_of::<u32>())?),
            Shape::IntegersOut => Payload::IntegersOut(vec![0; count * size_of::<u32>()]),
        })
    }

    pub(super) fn block(&self, call: Call) -> Block {
        const FIRST_FIELD: usize = 0x50;
        let Call {
            window,
            procedure,
            dispatcher,
            is_ansi,
        } = call;
        let head = [window, self.number.into(), self.wide];
        let route = [procedure, dispatcher];
        let with_names =
            |block: Block, at: usize, fields: [usize; 2], names: &[Option<String>; 2]| {
                fields
                    .into_iter()
                    .zip(names)
                    .fold(block, |block, (field, name)| match name {
                        Some(name) => block.behind(at + field, &encoded(name, is_ansi)),
                        None => block,
                    })
            };
        let room = |callback: u32, before: &[u64], len: usize| {
            let block = Block::captured(callback)
                .words(&head)
                .words(&route)
                .words(before);
            let field = block.bytes.len();
            block.words(&[0, len as u64]).behind(field, &vec![0; len])
        };
        match &self.payload {
            Payload::Nothing => Block::new(callback::WORDS)
                .words(&head)
                .words(&[self.long])
                .words(&route),
            Payload::Structure(shape, bytes) => Block::new(shape.callback)
                .words(&head)
                .raw(bytes)
                .words(&route),
            Payload::Creation(bytes, names) => {
                const AT: usize = 0x48;
                let block = Block::captured(callback::CREATION)
                    .words(&head)
                    .words(&[1])
                    .raw(bytes)
                    .words(&route);
                with_names(block, AT, CREATION_NAMES, names)
            }
            Payload::ChildCreation(bytes, names) => {
                const AT: usize = 0x40;
                let block = Block::captured(callback::CHILD_CREATION)
                    .words(&head)
                    .raw(bytes)
                    .words(&route);
                with_names(block, AT, CHILD_CREATION_NAMES, names)
            }
            Payload::Frame(rects, position) => {
                const ROOM: usize = 3 * RECT_LEN + 8;
                let mut bytes: Vec<u8> = rects.iter().flat_map(bytes_of).collect();
                bytes.resize(ROOM, 0);
                Block::new(callback::FRAME)
                    .words(&head)
                    .words(&route)
                    .raw(&bytes)
                    .raw(&bytes_of(position))
            }
            Payload::Text { callback, text } => Block::captured(*callback)
                .words(&head)
                .words(&route)
                .words(&[0])
                .behind(FIRST_FIELD, &encoded(text, is_ansi)),
            Payload::TextOut(letters, _) => {
                room(callback::TEXT_OUT, &[], letters * letter_len(is_ansi))
            }
            Payload::LineOut(letters, _) => {
                let len = usize::from(*letters).max(2) * letter_len(is_ansi);
                room(callback::LINE_OUT, &[(*letters).into()], len)
            }
            Payload::IntegersOut(bytes) => room(callback::INTEGERS_OUT, &[], bytes.len()),
            Payload::Data { kind, len, bytes } => {
                const DATA_FIELD: usize = 0x58;
                let block = Block::captured(callback::DATA)
                    .words(&head)
                    .words(&[1, *kind, (*len).into(), 0])
                    .words(&route);
                if bytes.is_empty() {
                    block
                } else {
                    block.behind(DATA_FIELD, bytes)
                }
            }
            Payload::Device(bytes) => Block::captured(callback::DEVICE)
                .words(&head)
                .words(&route)
                .words(&[0, (is_ansi && !self.is_ansi).into()])
                .behind(FIRST_FIELD, bytes),
            Payload::DialogCode(message) => Block::new(callback::DIALOG_CODE)
                .words(&head)
                .words(&[message.is_some().into()])
                .words(&route)
                .raw(&bytes_of(&message.unwrap_or_default())),
            Payload::NumbersOut(_) => Block::new(callback::NUMBERS_OUT)
                .words(&head[..2])
                .words(&route),
            Payload::NumberOut(_) => Block::new(callback::NUMBER_OUT)
                .words(&head)
                .words(&[self.long])
                .words(&route),
            Payload::RectOut(_) => Block::new(callback::RECT_OUT).words(&head).words(&route),
            Payload::Integers(bytes) => {
                const FIELD: usize = 0x40;
                Block::captured(callback::INTEGERS)
                    .words(&head)
                    .words(&[0])
                    .words(&route)
                    .behind(FIELD, bytes)
            }
        }
    }

    pub(super) fn absorb(&mut self, answer: u64, bytes: &[u8], is_ansi: bool) {
        let text = || {
            let len = (answer as usize).saturating_mul(letter_len(is_ansi));
            let is_failure = answer as i32 == -1;
            decoded(
                &bytes[..if is_failure { 0 } else { len.min(bytes.len()) }],
                is_ansi,
            )
        };
        match &mut self.payload {
            Payload::Structure(shape, kept) if shape.is_changed && bytes.len() >= kept.len() => {
                let len = kept.len();
                kept.copy_from_slice(&bytes[..len]);
            }
            Payload::Frame(rects, _) => {
                for (rect, bytes) in rects.iter_mut().zip(bytes.as_chunks::<RECT_LEN>().0) {
                    *rect = value_of(bytes).unwrap_or(*rect);
                }
            }
            Payload::TextOut(_, kept) | Payload::LineOut(_, kept) => *kept = text(),
            Payload::NumbersOut(kept) => *kept = value_of(bytes).unwrap_or(*kept),
            Payload::NumberOut(kept) => *kept = value_of(bytes).unwrap_or(*kept),
            Payload::RectOut(kept) => *kept = value_of(bytes).unwrap_or(*kept),
            Payload::IntegersOut(kept) => {
                let len = kept.len().min(bytes.len());
                kept[..len].copy_from_slice(&bytes[..len]);
            }
            _ => {}
        }
    }

    pub(super) fn hand_back(&self, answer: u64) -> u64 {
        self.write_back(answer).unwrap_or_else(|status| {
            tracing::debug!(%status, number = self.number, "failed to hand back a message");
            0
        })
    }

    fn write_back(&self, answer: u64) -> Result<u64, NtStatus> {
        let is_failure = answer as i32 == -1;
        match &self.payload {
            Payload::Structure(shape, bytes) if shape.is_changed => copy_out(self.long, bytes)?,
            Payload::Frame(rects, _) => User::new(self.long).write_all(rects)?,
            Payload::TextOut(room, text) if !is_failure => {
                let written = write_terminated(self.long, *room, text, self.is_ansi)?;
                return Ok(written as u64);
            }
            Payload::LineOut(room, text) => {
                let letter_len = letter_len(self.is_ansi);
                let room = usize::from(*room) * letter_len;
                let mut bytes = if self.is_ansi {
                    to_ansi_within(text, room)
                } else {
                    to_utf16_bytes(text)
                };
                bytes.truncate(room);
                let written = bytes.len() / letter_len;
                bytes.resize((bytes.len() + 2).min(room), 0);
                copy_out(self.long, &bytes)?;
                return Ok(written as u64);
            }
            Payload::NumbersOut(numbers) => {
                for (number, at) in numbers.iter().zip([self.wide, self.long]) {
                    if at != 0 {
                        User::new(at).write(*number)?;
                    }
                }
            }
            Payload::NumberOut(number) if self.wide != 0 => User::new(self.wide).write(*number)?,
            Payload::RectOut(rect) => User::new(self.long).write(*rect)?,
            Payload::IntegersOut(bytes) if !is_failure => {
                let len = (answer as usize).saturating_mul(size_of::<u32>());
                copy_out(self.long, &bytes[..len.min(bytes.len())])?;
            }
            _ => {}
        }
        Ok(answer)
    }
}

pub(super) fn text_len(text: &str, is_ansi: bool) -> u64 {
    if is_ansi {
        to_ansi(text).len() as u64
    } else {
        text.encode_utf16().count() as u64
    }
}

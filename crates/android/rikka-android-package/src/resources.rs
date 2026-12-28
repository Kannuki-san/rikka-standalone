use std::collections::BTreeMap;

use crate::pool::Pool;
use crate::read::{Bytes, Value};
use crate::{Error, Result};

const TABLE: u16 = 0x0002;
const TEXTS: u16 = 0x0001;
const PACKAGE: u16 = 0x0200;
const TYPE: u16 = 0x0201;
const NO_ENTRY: u32 = u32::MAX;
const IS_COMPLEX: u16 = 1;
const IS_COMPACT: u16 = 1 << 3;
const IS_SPARSE: u8 = 1;
const HAS_SHORT_OFFSETS: u8 = 1 << 1;
const REFERENCE_DEPTH: usize = 16;
const ANY_DENSITY: u16 = 0xfffe;

/// What a device is like, as far as it decides between values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    /// Two letters each, best first.
    pub languages: Vec<(String, Option<String>)>,
    pub density: u16,
    pub sdk: u16,
    pub is_night: bool,
}

/// A picture for one density.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub path: String,
    pub density: u16,
}

/// The table of an app's resources.
#[derive(Clone, Debug, Default)]
pub struct Resources {
    entries: BTreeMap<u32, Vec<Choice>>,
}

#[derive(Clone, Debug)]
struct Choice {
    device: Device,
    value: Value,
}

#[derive(Clone, Copy, Debug, Default)]
struct Device {
    network: u32,
    language: [u8; 2],
    region: [u8; 2],
    density: u16,
    sdk: u16,
    ui_mode: u8,
    /// Whether it asks for anything else that is not looked at.
    is_special: bool,
}

impl Resources {
    /// Reads the bytes of `resources.arsc`.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        Self::parse(Bytes(bytes)).ok_or(Error::Broken("resource table"))
    }

    fn parse(bytes: Bytes<'_>) -> Option<Self> {
        if bytes.u16(0)? != TABLE {
            return None;
        }
        let mut texts = Pool::default();
        let mut resources = Self::default();
        for (kind, chunk) in bytes.from(bytes.header_len()?)?.chunks() {
            match kind {
                TEXTS => texts = Pool::read(chunk)?,
                PACKAGE => {
                    let package = chunk.u32(8)?;
                    for (kind, chunk) in chunk.from(chunk.header_len()?)?.chunks() {
                        if kind == TYPE {
                            resources.add_type(package, chunk, &texts);
                        }
                    }
                }
                _ => {}
            }
        }
        Some(resources)
    }

    fn add_type(&mut self, package: u32, chunk: Bytes<'_>, texts: &Pool) -> Option<()> {
        let kind = u32::from(chunk.u8(8)?);
        let flags = chunk.u8(9)?;
        let count = chunk.u32(12)? as usize;
        let start = chunk.u32(16)? as usize;
        let device = Device::read(chunk.from(20)?)?;
        let offsets = chunk.from(chunk.header_len()?)?;
        for index in 0..count {
            let (entry, offset) = if flags & IS_SPARSE != 0 {
                let entry = offsets.u16(index * 4)?;
                (u32::from(entry), u32::from(offsets.u16(index * 4 + 2)?) * 4)
            } else if flags & HAS_SHORT_OFFSETS != 0 {
                match offsets.u16(index * 2)? {
                    u16::MAX => continue,
                    offset => (index as u32, u32::from(offset) * 4),
                }
            } else {
                match offsets.u32(index * 4)? {
                    NO_ENTRY => continue,
                    offset => (index as u32, offset),
                }
            };
            let Some(value) = chunk
                .from(start + offset as usize)
                .and_then(|at| value(at, texts))
            else {
                continue;
            };
            let number = package << 24 | kind << 16 | entry;
            self.entries
                .entry(number)
                .or_default()
                .push(Choice { device, value });
        }
        Some(())
    }

    /// Adds what a split has for other devices or parts of the app.
    pub(crate) fn add(&mut self, other: &Self) {
        for (number, choices) in &other.entries {
            let known = self.entries.entry(*number).or_default();
            known.extend(choices.iter().cloned());
        }
    }

    /// The value of a resource that fits a device best.
    pub fn get(&self, number: u32, selection: &Selection) -> Option<&Value> {
        let mut number = number;
        for _ in 0..REFERENCE_DEPTH {
            let choices = self.entries.get(&number)?.iter();
            let best = choices
                .filter_map(|choice| Some((choice.device.fits(selection)?, choice)))
                .max_by_key(|(quality, _)| *quality)?;
            match &best.1.value {
                Value::Reference(next) => number = *next,
                value => return Some(value),
            }
        }
        None
    }

    /// The files of a picture, for all densities.
    pub fn pictures(&self, number: u32) -> Vec<Picture> {
        let mut found = Vec::new();
        let mut waiting = vec![number];
        let mut seen = Vec::new();
        while let Some(number) = waiting.pop() {
            if seen.contains(&number) {
                continue;
            }
            seen.push(number);
            for choice in self.entries.get(&number).into_iter().flatten() {
                match &choice.value {
                    Value::Text(path) => found.push(Picture {
                        path: path.clone(),
                        density: choice.device.density,
                    }),
                    Value::Reference(next) => waiting.push(*next),
                    _ => {}
                }
            }
        }
        found
    }
}

fn value(entry: Bytes<'_>, texts: &Pool) -> Option<Value> {
    let flags = entry.u16(2)?;
    if flags & IS_COMPACT != 0 {
        let kind = (flags >> 8) as u8;
        return Some(Value::new(kind, entry.u32(4)?, |index| texts.owned(index)));
    }
    if flags & IS_COMPLEX != 0 {
        return None;
    }
    let value = entry.from(usize::from(entry.u16(0)?))?;
    Some(Value::new(value.u8(3)?, value.u32(4)?, |index| {
        texts.owned(index)
    }))
}

impl Device {
    fn read(bytes: Bytes<'_>) -> Option<Self> {
        let len = bytes.u32(0)? as usize;
        let within = |at: usize, len_needed: usize| at + len_needed <= len;
        let byte = |at: usize| if within(at, 1) { bytes.u8(at) } else { Some(0) };
        let half = |at: usize| {
            if within(at, 2) {
                bytes.u16(at)
            } else {
                Some(0)
            }
        };
        let word = |at: usize| {
            if within(at, 4) {
                bytes.u32(at)
            } else {
                Some(0)
            }
        };
        Some(Self {
            network: word(4)?,
            language: [byte(8)?, byte(9)?],
            region: [byte(10)?, byte(11)?],
            density: half(14)?,
            sdk: half(24)?,
            ui_mode: byte(29)?,
            is_special: byte(12)? != 0
                || word(16)? & 0x00ff_ffff != 0
                || word(20)? != 0
                || byte(28)? != 0
                || half(30)? != 0
                || word(32)? != 0,
        })
    }

    /// How well a value for this device suits another, if it does at all.
    fn fits(&self, selection: &Selection) -> Option<(usize, bool, bool, i32, u16)> {
        const NIGHT_MASK: u8 = 0x30;
        const NIGHT: u8 = 0x20;
        const TYPE_MASK: u8 = 0x0f;
        const DESKTOP: u8 = 2;
        if self.network != 0 || self.sdk > selection.sdk || self.is_special {
            return None;
        }
        let kind = self.ui_mode & TYPE_MASK;
        if kind != 0 && kind != DESKTOP {
            return None;
        }
        let night = self.ui_mode & NIGHT_MASK;
        if night != 0 && (night == NIGHT) != selection.is_night {
            return None;
        }
        let language = if self.language == [0; 2] {
            0
        } else {
            let rank = selection.languages.iter().position(|(language, region)| {
                let region = region.as_deref().unwrap_or_default().as_bytes();
                language.as_bytes() == self.language
                    && (self.region == [0; 2] || region == self.region)
            })?;
            let has_region = usize::from(self.region != [0; 2]);
            (selection.languages.len() - rank) * 2 + has_region
        };
        let density = match self.density {
            0 => i32::MIN / 2,
            ANY_DENSITY => i32::MAX,
            density if density >= selection.density => -i32::from(density - selection.density),
            density => -2 * i32::from(selection.density - density),
        };
        Some((language, night != 0, kind != 0, density, self.sdk))
    }
}

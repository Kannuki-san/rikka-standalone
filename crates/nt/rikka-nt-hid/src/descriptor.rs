use std::collections::BTreeMap;

/// The way a report goes, in the order Windows lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Input,
    Output,
    Feature,
}

impl Kind {
    pub(crate) const ALL: [Self; 3] = [Self::Input, Self::Output, Self::Feature];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Range {
    pub(crate) first: u16,
    pub(crate) last: u16,
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub(crate) kind: Kind,
    pub(crate) page: u16,
    pub(crate) usages: Range,
    pub(crate) is_alias: bool,
    pub(crate) is_range: bool,
    pub(crate) strings: Option<Range>,
    pub(crate) designators: Option<Range>,
    pub(crate) report: u8,
    pub(crate) bit: u32,
    pub(crate) size: u16,
    pub(crate) count: u16,
    pub(crate) flags: u32,
    pub(crate) collection: u16,
    pub(crate) logical: [i32; 2],
    pub(crate) physical: [i32; 2],
    pub(crate) units: u32,
    pub(crate) exponent: u32,
}

impl Item {
    const CONSTANT: u32 = 1;
    const VARIABLE: u32 = 2;
    const RELATIVE: u32 = 4;
    const NULL_STATE: u32 = 0x40;

    pub(crate) fn is_padding(&self) -> bool {
        self.flags & Self::CONSTANT != 0
    }

    pub(crate) fn is_variable(&self) -> bool {
        self.flags & Self::VARIABLE != 0
    }

    pub(crate) fn is_absolute(&self) -> bool {
        self.flags & Self::RELATIVE == 0
    }

    pub(crate) fn has_null(&self) -> bool {
        self.flags & Self::NULL_STATE != 0
    }

    pub(crate) fn is_button(&self) -> bool {
        self.size == 1 || !self.is_variable()
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Collection {
    pub(crate) usage: u16,
    pub(crate) page: u16,
    pub(crate) parent: u16,
    pub(crate) kind: u8,
    pub(crate) is_alias: bool,
    pub(crate) children: Vec<u16>,
}

/// How long the reports of a kind are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub kind: Kind,
    pub number: u8,
    /// With the byte the number is in.
    pub len: usize,
}

/// What a report descriptor says of the first device it describes.
#[derive(Clone, Debug, Default)]
pub struct Descriptor {
    pub(crate) items: Vec<Item>,
    pub(crate) collections: Vec<Collection>,
    bits: BTreeMap<(Kind, u8), u32>,
    has_numbers: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Globals {
    page: u16,
    logical: [i32; 2],
    is_logical_most_signed: bool,
    raw_logical_most: u32,
    physical: [i32; 2],
    units: u32,
    exponent: u32,
    size: u32,
    count: u32,
    report: u8,
}

#[derive(Clone, Debug, Default)]
struct Locals {
    usages: Vec<(Option<u16>, Range)>,
    first_usage: Option<(Option<u16>, u16)>,
    strings: Vec<Range>,
    first_string: Option<u16>,
    designators: Vec<Range>,
    first_designator: Option<u16>,
}

fn signed(value: u32, len: usize) -> i32 {
    match len {
        1 => i32::from(value as u8 as i8),
        2 => i32::from(value as u16 as i16),
        _ => value as i32,
    }
}

fn usage(value: u32, len: usize) -> (Option<u16>, u16) {
    const WITH_PAGE: usize = 4;
    (
        (len == WITH_PAGE).then_some((value >> 16) as u16),
        value as u16,
    )
}

impl Descriptor {
    /// Reads the first of the devices `bytes` describe.
    #[must_use]
    pub fn read(bytes: &[u8]) -> Self {
        const LONG_ITEM: u8 = 0xfe;
        let mut found = Self::default();
        let (mut globals, mut locals) = (Globals::default(), Locals::default());
        let mut saved = Vec::new();
        let mut open: Vec<u16> = Vec::new();
        let mut rest = bytes;
        while let Some((&head, behind)) = rest.split_first() {
            if head == LONG_ITEM {
                let len = behind.first().map_or(0, |len| usize::from(*len) + 2);
                rest = behind.get(len..).unwrap_or_default();
                continue;
            }
            let len = [0, 1, 2, 4][usize::from(head & 3)];
            let Some((data, behind)) = behind.split_at_checked(len) else {
                break;
            };
            rest = behind;
            let value = data
                .iter()
                .rev()
                .fold(0, |value, byte| value << 8 | u32::from(*byte));
            match (head >> 2 & 3, head >> 4) {
                (0, tag) => {
                    let is_done = found.take_main(tag, value, &globals, &locals, &mut open);
                    locals = Locals::default();
                    if is_done {
                        break;
                    }
                }
                (1, 10) => saved.push(globals),
                (1, 11) => globals = saved.pop().unwrap_or(globals),
                (1, tag) => globals.take(tag, value, len),
                (2, tag) => locals.take(tag, value, len),
                _ => {}
            }
            found.has_numbers |= head & 0xfc == 0x84;
        }
        found
    }

    fn take_main(
        &mut self,
        tag: u8,
        value: u32,
        globals: &Globals,
        locals: &Locals,
        open: &mut Vec<u16>,
    ) -> bool {
        const INPUT: u8 = 8;
        const OUTPUT: u8 = 9;
        const COLLECTION: u8 = 10;
        const FEATURE: u8 = 11;
        const END: u8 = 12;
        match tag {
            INPUT => self.take_fields(Kind::Input, value, globals, locals, open),
            OUTPUT => self.take_fields(Kind::Output, value, globals, locals, open),
            FEATURE => self.take_fields(Kind::Feature, value, globals, locals, open),
            COLLECTION => self.open_collection(value as u8, globals, locals, open),
            END => {
                open.pop();
                return open.is_empty();
            }
            _ => {}
        }
        false
    }

    fn open_collection(
        &mut self,
        kind: u8,
        globals: &Globals,
        locals: &Locals,
        open: &mut Vec<u16>,
    ) {
        let parent = open.last().copied().unwrap_or_default();
        let (page, usages) = locals.usages.first().copied().unwrap_or_default();
        let number = self.collections.len() as u16;
        if let Some(above) = open.last() {
            self.collections[usize::from(*above)].children.push(number);
        }
        self.collections.push(Collection {
            usage: usages.first,
            page: page.unwrap_or(globals.page),
            parent,
            kind,
            is_alias: false,
            children: Vec::new(),
        });
        open.push(number);
    }

    fn take_fields(
        &mut self,
        kind: Kind,
        flags: u32,
        globals: &Globals,
        locals: &Locals,
        open: &[u16],
    ) {
        let bits = self.bits.entry((kind, globals.report)).or_default();
        let start = *bits;
        *bits += globals.size * globals.count;
        let first = Item {
            kind,
            page: globals.page,
            usages: Range::default(),
            is_alias: false,
            is_range: false,
            strings: locals.strings.first().copied(),
            designators: locals.designators.first().copied(),
            report: globals.report,
            bit: start,
            size: globals.size as u16,
            count: globals.count as u16,
            flags,
            collection: open.last().copied().unwrap_or_default(),
            logical: globals.logical(),
            physical: globals.physical,
            units: globals.units,
            exponent: globals.exponent,
        };
        if globals.count == 0 || globals.size == 0 {
            return;
        }
        if first.is_padding() || locals.usages.is_empty() {
            if !first.is_padding() {
                self.items.push(first);
            }
            return;
        }
        if first.is_variable() {
            self.take_variables(&first, locals);
        } else {
            let last = locals.usages.len() - 1;
            for (index, (page, usages)) in locals.usages.iter().enumerate() {
                self.items.push(Item {
                    page: page.unwrap_or(first.page),
                    usages: *usages,
                    is_range: usages.first != usages.last,
                    is_alias: index != last,
                    ..first.clone()
                });
            }
        }
    }

    fn take_variables(&mut self, all: &Item, locals: &Locals) {
        let mut left = all.count;
        let mut bit = all.bit;
        let last = locals.usages.len() - 1;
        for (index, (page, usages)) in locals.usages.iter().enumerate() {
            let named = usages.last.saturating_sub(usages.first).saturating_add(1);
            let count = if index == last { left } else { named.min(left) };
            if count == 0 {
                break;
            }
            let is_range = usages.first != usages.last;
            let last_usage = if is_range {
                usages.first.saturating_add(count.min(named) - 1)
            } else {
                usages.first
            };
            self.items.push(Item {
                page: page.unwrap_or(all.page),
                usages: Range {
                    first: usages.first,
                    last: last_usage,
                },
                is_range,
                bit,
                count,
                strings: locals.strings.get(index).copied().or(all.strings),
                designators: locals.designators.get(index).copied().or(all.designators),
                ..all.clone()
            });
            left -= count;
            bit += u32::from(count) * u32::from(all.size);
        }
    }

    /// Whether reports begin with their number on the wire.
    #[must_use]
    pub fn has_numbers(&self) -> bool {
        self.has_numbers
    }

    /// Every report there is.
    pub fn reports(&self) -> impl Iterator<Item = Report> + '_ {
        self.bits.iter().map(|((kind, number), bits)| Report {
            kind: *kind,
            number: *number,
            len: bits.div_ceil(8) as usize + 1,
        })
    }

    /// How long the longest report of a kind is, with the byte of its number;
    /// 0 without any.
    #[must_use]
    pub fn report_len(&self, kind: Kind) -> usize {
        let reports = self.reports().filter(|report| report.kind == kind);
        reports.map(|report| report.len).max().unwrap_or_default()
    }

    /// The page and usage of the device as a whole.
    #[must_use]
    pub fn usage(&self) -> (u16, u16) {
        let first = self.collections.first();
        first.map_or((0, 0), |first| (first.page, first.usage))
    }
}

impl Globals {
    fn take(&mut self, tag: u8, value: u32, len: usize) {
        match tag {
            0 => self.page = value as u16,
            1 => self.logical[0] = signed(value, len),
            2 => {
                self.logical[1] = signed(value, len);
                self.raw_logical_most = value;
                self.is_logical_most_signed = len == 4;
            }
            3 => self.physical[0] = signed(value, len),
            4 => self.physical[1] = signed(value, len),
            5 => self.exponent = value,
            6 => self.units = value,
            7 => self.size = value,
            8 => self.report = value as u8,
            9 => self.count = value,
            _ => {}
        }
    }

    fn logical(&self) -> [i32; 2] {
        let [least, most] = self.logical;
        if least >= 0 && most < least && !self.is_logical_most_signed {
            [least, self.raw_logical_most as i32]
        } else {
            [least, most]
        }
    }
}

impl Locals {
    fn take(&mut self, tag: u8, value: u32, len: usize) {
        match tag {
            0 => {
                let (page, usage) = usage(value, len);
                self.usages.push((
                    page,
                    Range {
                        first: usage,
                        last: usage,
                    },
                ));
            }
            1 => self.first_usage = Some(usage(value, len)),
            2 => {
                let (page, last) = usage(value, len);
                if let Some((first_page, first)) = self.first_usage.take() {
                    self.usages
                        .push((first_page.or(page), Range { first, last }));
                }
            }
            3 => self.designators.push(single(value)),
            4 => self.first_designator = Some(value as u16),
            5 => {
                let first = self.first_designator.take().unwrap_or(value as u16);
                self.designators.push(Range {
                    first,
                    last: value as u16,
                });
            }
            7 => self.strings.push(single(value)),
            8 => self.first_string = Some(value as u16),
            9 => {
                let first = self.first_string.take().unwrap_or(value as u16);
                self.strings.push(Range {
                    first,
                    last: value as u16,
                });
            }
            _ => {}
        }
    }
}

fn single(value: u32) -> Range {
    Range {
        first: value as u16,
        last: value as u16,
    }
}

use crate::descriptor::{Descriptor, Item, Kind, Range};

const MAGIC: [u8; 8] = *b"HidP KDR";

#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn byte(&mut self, value: u8) -> &mut Self {
        self.0.push(value);
        self
    }

    fn half(&mut self, value: u16) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }

    fn word(&mut self, value: u32) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }

    fn zeros(&mut self, count: usize) -> &mut Self {
        self.0.resize(self.0.len() + count, 0);
        self
    }

    fn range(&mut self, range: Range) -> &mut Self {
        self.half(range.first).half(range.last)
    }
}

impl Descriptor {
    /// What `hid.dll` works with to take reports apart. It goes through the
    /// children of a collection from the last to the first.
    #[must_use]
    pub fn preparsed(&self) -> Vec<u8> {
        const CAP_LEN: usize = 104;
        let mut caps = Bytes::default();
        let mut counts = Vec::new();
        for kind in Kind::ALL {
            let items: Vec<_> = self.items.iter().filter(|item| item.kind == kind).collect();
            let mut data_index = 0;
            for item in &items {
                self.put(&mut caps, item, &mut data_index);
            }
            counts.push(items.len() as u16);
        }
        let (page, usage) = self.usage();
        let mut bytes = Bytes(MAGIC.to_vec());
        bytes.half(usage).half(page).half(0).half(0);
        let mut first = 0;
        for (kind, count) in Kind::ALL.into_iter().zip(counts) {
            let last = first + count;
            bytes
                .half(first)
                .half(count)
                .half(last)
                .half(self.report_len(kind) as u16);
            first = last;
        }
        bytes
            .half((usize::from(first) * CAP_LEN) as u16)
            .half(self.collections.len() as u16);
        bytes.0.extend(caps.0);
        for (number, collection) in self.collections.iter().enumerate() {
            let siblings = &self.collections[usize::from(collection.parent)].children;
            let place = siblings
                .iter()
                .position(|child| usize::from(*child) == number);
            let next = place
                .and_then(|place| place.checked_sub(1))
                .map_or(0, |place| siblings[place]);
            bytes
                .half(collection.usage)
                .half(collection.page)
                .half(collection.parent)
                .half(collection.children.len() as u16)
                .half(next)
                .half(collection.children.last().copied().unwrap_or_default())
                .word(u32::from(collection.kind) | u32::from(collection.is_alias) << 8);
        }
        bytes.0
    }

    fn put(&self, caps: &mut Bytes, item: &Item, data_index: &mut u16) {
        const IS_ARRAY_WITH_MORE: u8 = 1;
        const IS_BUTTON: u8 = 4;
        const IS_ABSOLUTE: u8 = 8;
        const IS_RANGE: u8 = 0x10;
        const IS_ALIAS: u8 = 0x20;
        const HAS_STRINGS: u8 = 0x40;
        const HAS_DESIGNATORS: u8 = 0x80;
        const UNKNOWN_LEN: usize = 32;
        const NUMBER_LEN: u32 = 1;
        let bits = u32::from(item.size) * u32::from(item.count);
        let end = item.bit + bits;
        let collection = self.collections.get(usize::from(item.collection));
        let is_wide = |range: Option<Range>| range.is_some_and(|range| range.first != range.last);
        let flags = [
            (item.is_alias && !item.is_variable(), IS_ARRAY_WITH_MORE),
            (item.is_button(), IS_BUTTON),
            (item.is_absolute(), IS_ABSOLUTE),
            (item.is_range, IS_RANGE),
            (item.is_alias && item.is_variable(), IS_ALIAS),
            (is_wide(item.strings), HAS_STRINGS),
            (is_wide(item.designators), HAS_DESIGNATORS),
        ];
        let flags = flags
            .into_iter()
            .fold(0, |all, (is_set, bit)| if is_set { all | bit } else { all });
        let data = Range {
            first: *data_index,
            last: *data_index + (item.usages.last - item.usages.first),
        };
        *data_index = data.last + 1;
        caps.half(item.page)
            .byte(item.report)
            .byte((item.bit % 8) as u8)
            .half(item.size)
            .half(item.count)
            .half((item.bit / 8 + NUMBER_LEN) as u16)
            .half(bits as u16)
            .word(item.flags)
            .half((end.div_ceil(8) + NUMBER_LEN) as u16)
            .half(item.collection)
            .half(collection.map_or(0, |collection| collection.page))
            .half(collection.map_or(0, |collection| collection.usage))
            .byte(flags)
            .zeros(3 + UNKNOWN_LEN)
            .range(item.usages)
            .range(item.strings.unwrap_or_default())
            .range(item.designators.unwrap_or_default())
            .range(data);
        if item.is_button() {
            caps.word(item.logical[0] as u32)
                .word(item.logical[1] as u32)
                .zeros(12);
        } else {
            caps.byte(item.has_null().into()).zeros(3);
            for value in item.logical.into_iter().chain(item.physical) {
                caps.word(value as u32);
            }
        }
        caps.word(item.units).word(item.exponent);
    }
}

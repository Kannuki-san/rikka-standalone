pub(super) mod callback {
    pub(crate) const DATA: u32 = 0;
    pub(crate) const WORDS: u32 = 2;
    pub(crate) const DIALOG_CODE: u32 = 4;
    pub(crate) const LINE_OUT: u32 = 7;
    pub(crate) const CREATION: u32 = 10;
    pub(crate) const CHILD_CREATION: u32 = 15;
    pub(crate) const FRAME: u32 = 21;
    pub(crate) const TEXT: u32 = 26;
    pub(crate) const TEXT_OR_NOTHING: u32 = 27;
    pub(crate) const DEVICE: u32 = 28;
    pub(crate) const NUMBERS_OUT: u32 = 31;
    pub(crate) const NUMBER_OUT: u32 = 33;
    pub(crate) const RECT_OUT: u32 = 34;
    pub(crate) const TEXT_OUT: u32 = 35;
    pub(crate) const INTEGERS: u32 = 36;
    pub(crate) const INTEGERS_OUT: u32 = 37;
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Structure {
    pub(super) callback: u32,
    pub(super) len: usize,
    pub(super) is_changed: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Shape {
    Words,
    Letter { leads_high: bool },
    Structure(Structure),
    Creation,
    ChildCreation,
    Frame,
    Text { callback: u32 },
    TextOut,
    TextLen,
    LineOut,
    Data,
    Device,
    DialogCode,
    NumbersOut,
    NumberOut,
    RectOut,
    Integers,
    IntegersOut,
}

const fn structure(callback: u32, len: usize, is_changed: bool) -> Shape {
    Shape::Structure(Structure {
        callback,
        len,
        is_changed,
    })
}

fn list_text(style: u32, has_strings: u32, text: Shape) -> Shape {
    const IS_OWNER_DRAWN: u32 = 0x10 | 0x20;
    if style & IS_OWNER_DRAWN != 0 && style & has_strings == 0 {
        Shape::Words
    } else {
        text
    }
}

pub(super) fn of(number: u32, style: u32) -> Shape {
    const LIST_HAS_STRINGS: u32 = 0x40;
    const BOX_HAS_STRINGS: u32 = 0x200;
    const TEXT: Shape = Shape::Text {
        callback: callback::TEXT,
    };
    match number {
        0x0001 | 0x0081 => Shape::Creation,
        0x000c | 0x001a | 0x00c2 => Shape::Text {
            callback: callback::TEXT_OR_NOTHING,
        },
        0x001b | 0x0145 | 0x018d | 0x0196 => TEXT,
        0x000d | 0x030c => Shape::TextOut,
        0x000e | 0x0149 | 0x018a => Shape::TextLen,
        0x0024 => structure(18, 0x28, true),
        0x002b => structure(12, 0x40, false),
        0x002c => structure(16, 0x20, true),
        0x002d => structure(11, 0x20, false),
        0x0039 => structure(9, 0x38, false),
        0x002f | 0x00cc | 0x0102 | 0x0103 | 0x0106 | 0x0107 | 0x0120 => {
            Shape::Letter { leads_high: false }
        }
        0x010f | 0x0286 => Shape::Letter { leads_high: true },
        0x0046 => structure(22, 0x28, true),
        0x0047 => structure(17, 0x28, false),
        0x004a => Shape::Data,
        0x0053 => structure(13, 0x28, false),
        0x007c | 0x007d => structure(39, 0x08, true),
        0x0083 => Shape::Frame,
        0x0087 => Shape::DialogCode,
        0x008b | 0x00b3 | 0x00b4 | 0x0198 | 0x0214 | 0x0216 | 0x02e0 => structure(20, 0x10, true),
        0x00b0 | 0x00e3 | 0x0140 | 0x0229 => Shape::NumbersOut,
        0x00b2 | 0x0152 => Shape::RectOut,
        0x00c4 => Shape::LineOut,
        0x00cb | 0x0192 => Shape::Integers,
        0x0191 => Shape::IntegersOut,
        0x00e9 | 0x00ea => structure(19, 0x1c, true),
        0x00eb => structure(105, 0x3c, true),
        0x0143 | 0x014a | 0x014c | 0x014d | 0x0158 => list_text(style, BOX_HAS_STRINGS, TEXT),
        0x0148 => list_text(style, BOX_HAS_STRINGS, Shape::TextOut),
        0x0164 => structure(104, 0x40, true),
        0x0180 | 0x0181 | 0x018c | 0x018f | 0x01a2 | 0x01aa..=0x01ad => {
            list_text(style, LIST_HAS_STRINGS, TEXT)
        }
        0x0189 => list_text(style, LIST_HAS_STRINGS, Shape::TextOut),
        0x01eb => Shape::NumberOut,
        0x0219 => Shape::Device,
        0x0213 => structure(30, 0x18, true),
        0x0220 => Shape::ChildCreation,
        0x02e4 => structure(126, 0x08, true),
        0x033f => structure(111, 0x8c, true),
        _ => Shape::Words,
    }
}

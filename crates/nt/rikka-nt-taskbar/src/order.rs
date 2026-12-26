const SIGNATURE: u32 = 0x3475_3423;
const DATA_AT: usize = 8;
const LEN: usize = DATA_AT + 956;

mod at {
    pub(super) const WINDOW: usize = 4;
    pub(super) const NUMBER: usize = 8;
    pub(super) const FLAGS: usize = 12;
    pub(super) const CALLBACK: usize = 16;
    pub(super) const ICON: usize = 20;
    pub(super) const TIP: usize = 24;
    pub(super) const STATE: usize = 280;
    pub(super) const STATE_MASK: usize = 284;
    pub(super) const TEXT: usize = 288;
    pub(super) const VERSION: usize = 800;
    pub(super) const TITLE: usize = 804;
    pub(super) const BALLOON_FLAGS: usize = 932;
    pub(super) const IDENTIFIER: usize = 936;
    pub(super) const BALLOON_ICON: usize = 952;
}

const TIP_UNITS: usize = 128;
const TEXT_UNITS: usize = 256;
const TITLE_UNITS: usize = 64;

const HAS_CALLBACK: u32 = 0x01;
const HAS_ICON: u32 = 0x02;
const HAS_TIP: u32 = 0x04;
const HAS_STATE: u32 = 0x08;
const HAS_BALLOON: u32 = 0x10;
const HAS_IDENTIFIER: u32 = 0x20;

const IS_HIDDEN: u32 = 1;

/// `NIM_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderKind {
    Add,
    Modify,
    Delete,
    SetFocus,
    SetVersion(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    None,
    Information,
    Warning,
    Error,
}

/// A text that shows for a while. An empty one takes the last away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Balloon {
    pub title: String,
    pub text: String,
    pub severity: Severity,
    /// A picture of its own in place of one for how serious it is.
    pub icon: Option<u32>,
}

/// What a program wants of an icon; it says nothing of the parts it leaves
/// out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub kind: OrderKind,
    pub window: u32,
    pub number: u32,
    /// Tells the icon in place of its window and number.
    pub identifier: Option<[u8; 16]>,
    /// The message that tells the window of clicks.
    pub callback: Option<u32>,
    pub icon: Option<u32>,
    pub tip: Option<String>,
    pub is_hidden: Option<bool>,
    pub balloon: Option<Balloon>,
}

impl Order {
    /// Reads what came with a `WM_COPYDATA`, unless it is something else.
    #[must_use]
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut bytes = bytes.to_vec();
        if bytes.len() < DATA_AT + at::STATE {
            return None;
        }
        bytes.resize(LEN.max(bytes.len()), 0);
        let word_at = |at: usize| {
            let word = bytes[at..].first_chunk().copied();
            word.map_or(0, u32::from_le_bytes)
        };
        if word_at(0) != SIGNATURE {
            return None;
        }
        let word = |at: usize| word_at(DATA_AT + at);
        let text = |at: usize, units: usize| {
            let bytes = &bytes[DATA_AT + at..][..units * 2];
            let units = bytes.as_chunks().0.iter().copied().map(u16::from_le_bytes);
            let units: Vec<_> = units.take_while(|unit| *unit != 0).collect();
            String::from_utf16_lossy(&units)
        };
        let flags = word(at::FLAGS);
        let has = |flag: u32| flags & flag != 0;
        let kind = match word_at(4) {
            0 => OrderKind::Add,
            1 => OrderKind::Modify,
            2 => OrderKind::Delete,
            3 => OrderKind::SetFocus,
            4 => OrderKind::SetVersion(word(at::VERSION)),
            _ => return None,
        };
        let balloon = || {
            const KIND: u32 = 0x0f;
            const OF_USER: u32 = 4;
            let flags = word(at::BALLOON_FLAGS);
            Balloon {
                title: text(at::TITLE, TITLE_UNITS),
                text: text(at::TEXT, TEXT_UNITS),
                severity: match flags & KIND {
                    1 => Severity::Information,
                    2 => Severity::Warning,
                    3 => Severity::Error,
                    _ => Severity::None,
                },
                icon: (flags & KIND == OF_USER)
                    .then(|| word(at::BALLOON_ICON))
                    .filter(|icon| *icon != 0),
            }
        };
        let identifier = bytes[DATA_AT + at::IDENTIFIER..].first_chunk().copied();
        Some(Self {
            kind,
            window: word(at::WINDOW),
            number: word(at::NUMBER),
            identifier: identifier.filter(|_| has(HAS_IDENTIFIER)),
            callback: has(HAS_CALLBACK).then(|| word(at::CALLBACK)),
            icon: has(HAS_ICON).then(|| word(at::ICON)),
            tip: has(HAS_TIP).then(|| text(at::TIP, TIP_UNITS)),
            is_hidden: (has(HAS_STATE) && word(at::STATE_MASK) & IS_HIDDEN != 0)
                .then(|| word(at::STATE) & IS_HIDDEN != 0),
            balloon: has(HAS_BALLOON).then(balloon),
        })
    }
}

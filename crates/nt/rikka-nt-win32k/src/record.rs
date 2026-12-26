use std::sync::atomic::{AtomicU32, Ordering};

use crate::attention::Attention;
use crate::messages::kinds;

pub(crate) const WORDS: usize = 16;

const FLAGS: usize = 0;
const NEWS: usize = 1;
const WAITING: usize = 2;
const LAST_ASKED: usize = 5;
const TEXT_SERVICES: usize = 6;
const FOCUS: usize = 8;
const ACTIVE: usize = 10;

const MUST_ASK: u32 = 1;
const IS_AT_SENT: u32 = 2;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Record([&'static [AtomicU32; WORDS]; 2]);

impl Record {
    pub(crate) fn new(words: [&'static [AtomicU32; WORDS]; 2]) -> Self {
        let record = Self(words);
        record.must_ask();
        record
    }

    fn for_each(self, index: usize, change: impl Fn(&AtomicU32)) {
        for words in self.0 {
            change(&words[index]);
        }
    }

    pub(crate) fn note(self, kinds: u32) {
        self.for_each(NEWS, |word| {
            word.fetch_or(kinds, Ordering::Release);
        });
        self.for_each(WAITING, |word| {
            word.fetch_or(kinds, Ordering::Release);
        });
    }

    pub(crate) fn must_ask(self) {
        self.for_each(FLAGS, |word| {
            word.fetch_or(MUST_ASK, Ordering::Release);
        });
    }

    pub(crate) fn begin_look(self) {
        self.for_each(FLAGS, |word| {
            word.fetch_and(!MUST_ASK, Ordering::AcqRel);
        });
        self.for_each(NEWS, |word| word.store(0, Ordering::Release));
        self.for_each(WAITING, |word| word.store(0, Ordering::Release));
        self.for_each(LAST_ASKED, |word| {
            word.store(crate::messages::milliseconds(), Ordering::Release)
        });
    }

    pub(crate) fn note_unknown(self) {
        self.note(kinds::ALL);
    }

    pub(crate) fn set_at_sent(self, is_at_sent: bool) {
        if is_at_sent {
            self.for_each(FLAGS, |word| {
                word.fetch_or(IS_AT_SENT, Ordering::Release);
            });
        } else {
            self.for_each(FLAGS, |word| {
                word.fetch_and(!IS_AT_SENT, Ordering::Release);
            });
        }
    }

    pub(crate) fn set_text_services(self, state: u32) {
        self.for_each(TEXT_SERVICES, |word| word.store(state, Ordering::Release));
    }

    pub(crate) fn text_services(self) -> u32 {
        self.0[0][TEXT_SERVICES].load(Ordering::Acquire)
    }

    pub(crate) fn set_attention(self, attention: Attention) {
        self.for_each(FOCUS, |word| word.store(attention.focus, Ordering::Release));
        self.for_each(ACTIVE, |word| {
            word.store(attention.active, Ordering::Release)
        });
    }
}

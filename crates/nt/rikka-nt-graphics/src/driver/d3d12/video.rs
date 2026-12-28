use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{User, copy_out};
use rikka_nt_video::{Profile, Space};

use super::device::Owner;
use super::processor::MOST_STREAMS;
use crate::driver::result;
use crate::gpu::Device;
use crate::kmt::structures;
use crate::video::{Format, LEVELS, Task, profiles};

structures! {
    Question {
        kind: u32,
        padding: u32,
        information: u64,
        data: u64,
        len: u32,
        end: u32,
    }
}

mod question {
    pub(super) const DECODING: u32 = 0;
    pub(super) const PROFILES: u32 = 1;
    pub(super) const FORMATS: u32 = 2;
    pub(super) const CONVERSION: u32 = 3;
    pub(super) const ENCRYPTIONS: u32 = 4;
    pub(super) const PROCESSING: u32 = 5;
    pub(super) const STREAMS: u32 = 6;
    pub(super) const REFERENCES: u32 = 7;
    pub(super) const HEAP_LEN: u32 = 8;
    pub(super) const PROCESSOR_LEN: u32 = 9;
    pub(super) const PROFILE_COUNT: u32 = 10;
    pub(super) const FORMAT_COUNT: u32 = 11;
    pub(super) const ENCRYPTION_COUNT: u32 = 12;
    pub(super) const HISTOGRAM: u32 = 18;
    pub(super) const AREAS: u32 = 19;
    pub(super) const EXTENSION_COUNT: u32 = 22;
    pub(super) const PROTECTED_DECODING: u32 = 28;
    pub(super) const PROTECTED_PROCESSING: u32 = 29;
    pub(super) const PROTECTED_ESTIMATING: u32 = 30;
    pub(super) const ARCHITECTURE: u32 = 46;
}

const NOT_ENCRYPTED: [u32; 4] = [0x1b81_bed0, 0x11d3_a0c7, 0xc000_84b9, 0xc573_2e4f];

fn bytes_of(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

struct Words(Vec<u32>);

impl Words {
    fn at(&self, index: usize) -> u32 {
        self.0.get(index).copied().unwrap_or_default()
    }

    fn pointer(&self, index: usize) -> u64 {
        u64::from(self.at(index)) | u64::from(self.at(index + 1)) << 32
    }

    fn put(&mut self, at: usize, words: &[u32]) {
        for (to, word) in self.0.iter_mut().skip(at).zip(words) {
            *to = *word;
        }
    }

    fn clear(&mut self, from: usize) {
        if let Some(rest) = self.0.get_mut(from..) {
            rest.fill(0);
        }
    }

    fn profile(&self, at: usize) -> Option<Profile> {
        let words: [u32; 4] = std::array::from_fn(|index| self.at(at + index));
        Profile::from_identifier(bytes_of(&words).as_array()?)
    }

    fn is_plain(&self, at: usize) -> bool {
        (0..NOT_ENCRYPTED.len()).all(|index| self.at(at + index) == NOT_ENCRYPTED[index])
    }

    fn is_picture(&self, at: usize) -> bool {
        Format::from_number(self.at(at)).is_some() && Space::from_number(self.at(at + 1)).is_some()
    }
}

fn formats(device: &Device, profile: Option<Profile>) -> Vec<u32> {
    const NV12: u32 = 103;
    const P010: u32 = 104;
    let is_made = |format: &u32| {
        let task = profile.map(|profile| Task {
            profile,
            format: *format,
            size: [0; 2],
        });
        task.is_some_and(|task| task.limits(device).is_some())
    };
    [NV12, P010].into_iter().filter(is_made).collect()
}

fn answer_decoding(device: &Device, words: &mut Words) {
    const ANSWERS: usize = 16;
    const IS_SUPPORTED: u32 = 1;
    const ANY_REFERENCES: u32 = 2;
    let task = words.profile(1).map(|profile| Task {
        profile,
        format: words.at(12),
        size: [words.at(10), words.at(11)],
    });
    let is_known = words.is_plain(5) && task.is_some_and(|task| task.limits(device).is_some());
    words.clear(ANSWERS);
    if is_known {
        words.put(ANSWERS, &[IS_SUPPORTED, 0, ANY_REFERENCES]);
    }
}

fn answer_processing(words: &mut Words) {
    const ANSWERS: usize = 14;
    const IS_SUPPORTED: u32 = 1;
    const LARGEST: u32 = 16384;
    const NO_LIMITS: u32 = 0;
    const FEATURES: u32 = 0x1 | 0x2 | 0x8 | 0x10 | 0x20;
    const BOB: u32 = 1;
    let is_mono = words.at(6) == 0 && words.at(11) == 0;
    let fits = [1, 2]
        .map(|side| words.at(side))
        .iter()
        .all(|side| *side <= LARGEST);
    let is_known = is_mono && fits && words.is_picture(3) && words.is_picture(9);
    words.clear(ANSWERS);
    if !is_known {
        return;
    }
    let filters = (1 << LEVELS.len()) - 1;
    let sizes = [LARGEST, LARGEST, 1, 1, NO_LIMITS];
    words.put(ANSWERS, &[IS_SUPPORTED]);
    words.put(ANSWERS + 1, &sizes);
    words.put(ANSWERS + 6, &[FEATURES, BOB, 0, filters]);
    for (index, levels) in LEVELS.iter().enumerate() {
        let [least, most, usual] =
            [levels.least, levels.most, levels.usual].map(i32::cast_unsigned);
        let range = [least, most, usual, levels.step.to_bits()];
        words.put(ANSWERS + 10 + index * range.len(), &range);
    }
}

fn answer(device: &Device, kind: u32, words: &mut Words) -> Result<(), NtStatus> {
    const YES: u32 = 1;
    const IS_THERE: usize = 1;
    match kind {
        question::DECODING => answer_decoding(device, words),
        question::PROFILES => {
            let known = profiles(device);
            let count = known.len().min(words.at(1) as usize);
            let names: Vec<_> = known[..count]
                .iter()
                .flat_map(|profile| profile.identifier())
                .collect();
            copy_out(words.pointer(2), &names)?;
        }
        question::FORMATS => {
            let formats = formats(device, words.profile(1));
            let count = formats.len().min(words.at(10) as usize);
            copy_out(words.pointer(12), &bytes_of(&formats[..count]))?;
        }
        question::ENCRYPTIONS => {
            if words.at(5) > 0 {
                copy_out(words.pointer(6), &bytes_of(&NOT_ENCRYPTED))?;
            }
        }
        question::PROFILE_COUNT => words.put(1, &[profiles(device).len() as u32]),
        question::FORMAT_COUNT => {
            let count = formats(device, words.profile(1)).len();
            words.put(10, &[count as u32]);
        }
        question::ENCRYPTION_COUNT => words.put(5, &[1]),
        question::PROCESSING => answer_processing(words),
        question::STREAMS => words.put(1, &[MOST_STREAMS]),
        question::REFERENCES => words.clear(9),
        question::HEAP_LEN => words.clear(18),
        question::PROCESSOR_LEN => words.clear(16),
        question::CONVERSION => words.clear(19),
        question::HISTOGRAM => words.clear(8),
        question::AREAS => {
            let decodes = !profiles(device).is_empty();
            words.put(IS_THERE, &[decodes.into(), YES, 0]);
        }
        question::EXTENSION_COUNT => words.put(1, &[0]),
        question::PROTECTED_DECODING => words.put(10, &[0]),
        question::PROTECTED_PROCESSING | question::PROTECTED_ESTIMATING => words.put(1, &[0]),
        question::ARCHITECTURE => words.put(0, &[0]),
        _ => return Err(NtStatus::NOT_SUPPORTED),
    }
    Ok(())
}

pub(super) fn capabilities(owner: Owner, request: User<Question>) -> u32 {
    const WORD_LEN: usize = size_of::<u32>();
    let Some(state) = owner.get() else {
        return result::INVALID_ARGUMENT;
    };
    let told = || {
        let asked = request.read()?;
        let data = User::<u32>::new(asked.data);
        let mut words = Words(data.read_all(asked.len as usize / WORD_LEN)?);
        answer(state.gpu, asked.kind, &mut words)
            .inspect_err(|_| tracing::debug!(?asked, "unknown question about video"))?;
        tracing::debug!(asked.kind, words = ?&words.0[..words.0.len().min(24)], "answer about video");
        data.write_all(&words.0)
    };
    match told() {
        Ok(()) => result::OK,
        Err(_) => result::INVALID_ARGUMENT,
    }
}

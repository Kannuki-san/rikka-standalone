use rikka_nt_abi::NtStatus;
use rikka_nt_video::Profile;

use super::formats::number::four;
use crate::driver::fields::Fields;
use crate::gpu::Device;
use crate::video::{DESCRIPTION_LEN, SLICES_LEN, Task, configuration, profiles, ways};

mod question {
    pub(super) const PROFILE_COUNT: u32 = 14;
    pub(super) const PROFILES: u32 = 15;
    pub(super) const DECODED_COUNT: u32 = 16;
    pub(super) const DECODED: u32 = 17;
    pub(super) const BUFFER_COUNT: u32 = 18;
    pub(super) const BUFFERS: u32 = 19;
    pub(super) const CONFIGURATION_COUNT: u32 = 20;
    pub(super) const CONFIGURATIONS: u32 = 21;
    pub(super) const PROCESSOR_COUNT: u32 = 22;
    pub(super) const PROCESSORS: u32 = 23;
    pub(super) const TARGET_COUNT: u32 = 24;
    pub(super) const TARGETS: u32 = 25;
    pub(super) const OVERLAID_COUNT: u32 = 26;
    pub(super) const OVERLAID: u32 = 27;
    pub(super) const PROCESSOR: u32 = 28;
    pub(super) const TUNING: u32 = 29;
    pub(super) const FILTER: u32 = 30;
}

pub(super) mod buffer {
    pub(crate) const PARAMETERS: u32 = 150;
    pub(crate) const MATRICES: u32 = 154;
    pub(crate) const SLICES: u32 = 155;
    pub(crate) const BITSTREAM: u32 = 156;
}

const PROGRAM_MEMORY: u32 = 1;
const VIDEO_MEMORY: u32 = 2;

const WHOLE_PICTURES: [u32; 4] = [0x5a54_a0c9, 0x4bd9_c7ec, 0xc7f3_de8e, 0x3b39_c45d];
pub(super) const FIELD_BY_FIELD: [u32; 4] = [0x335a_a36e, 0x43a4_7884, 0x877f_919c, 0x7ee3_f3fa];

const X8R8G8B8: u32 = 22;
const A8R8G8B8: u32 = 21;
const A2R10G10B10: u32 = 35;
const TARGETS: [u32; 6] = [
    X8R8G8B8,
    A8R8G8B8,
    A2R10G10B10,
    four("YUY2"),
    four("NV12"),
    four("P010"),
];
const OVERLAID: [u32; 2] = [four("AYUV"), A8R8G8B8];

#[derive(Clone, Copy, Debug)]
pub(super) struct Description {
    pub(super) size: [u32; 2],
    pub(super) format: u32,
}

impl Description {
    pub(super) fn read(asked: &mut Fields) -> Result<Self, NtStatus> {
        const REST: usize = 6;
        let [width, height, _, format] = asked.words()?;
        asked.words::<REST>()?;
        Ok(Self {
            size: [width, height],
            format,
        })
    }

    pub(super) fn task(&self, profile: Profile) -> Task {
        Task {
            profile,
            format: match &self.format.to_le_bytes() {
                b"NV12" => 103,
                b"P010" => 104,
                _ => 0,
            },
            size: self.size,
        }
    }
}

pub(super) fn identifier_at(address: u64) -> Result<[u32; 4], NtStatus> {
    Fields::new(address).words()
}

pub(super) fn profile_of(words: [u32; 4]) -> Option<Profile> {
    let mut bytes = [0; 16];
    for (to, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
        *to = word.to_le_bytes();
    }
    Profile::from_identifier(&bytes)
}

fn words_of(profile: Profile) -> impl Iterator<Item = u32> {
    let bytes = profile.identifier();
    let (words, _) = bytes.as_chunks();
    words
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect::<Vec<_>>()
        .into_iter()
}

fn decoded(device: &Device, asked: Option<(Profile, Description)>) -> Vec<u32> {
    let Some((profile, _)) = asked else {
        return Vec::new();
    };
    let makes = |format: &u32| {
        let description = Description {
            size: [0; 2],
            format: *format,
        };
        description.task(profile).limits(device).is_some()
    };
    let formats = [four("NV12"), four("P010")];
    formats.into_iter().filter(makes).collect()
}

fn buffers(asked: Option<(Profile, Description)>) -> Vec<[u32; 4]> {
    let Some((profile, description)) = asked else {
        return Vec::new();
    };
    let coded_len = description.task(profile).coded_len();
    [
        (buffer::PARAMETERS, DESCRIPTION_LEN),
        (buffer::MATRICES, DESCRIPTION_LEN),
        (buffer::SLICES, SLICES_LEN),
        (buffer::BITSTREAM, coded_len),
    ]
    .map(|(kind, len)| [kind, len, 1, PROGRAM_MEMORY])
    .to_vec()
}

fn processor(is_field_by_field: bool, target: u32) -> Vec<u32> {
    const STRETCHES_FIELDS: u32 = 0x2;
    const TUNES: u32 = 0xf;
    const OPERATIONS: u32 = 0x31ff;
    vec![
        VIDEO_MEMORY,
        0,
        0,
        target,
        if is_field_by_field {
            STRETCHES_FIELDS
        } else {
            0
        },
        TUNES,
        OPERATIONS,
        0,
        0,
    ]
}

fn tuning(kind: u32) -> Vec<u32> {
    const BRIGHTNESS: u32 = 1;
    const HUE: u32 = 4;
    const SATURATION: u32 = 8;
    const ONE: i32 = 1 << 16;
    const HUNDREDTH: i32 = ONE / 100;
    let range = match kind {
        BRIGHTNESS => [-100 * ONE, 100 * ONE, 0, ONE],
        HUE => [-180 * ONE, 180 * ONE, 0, ONE],
        SATURATION => [0, 3 * ONE, ONE, HUNDREDTH],
        _ => [0, 2 * ONE, ONE, HUNDREDTH],
    };
    range.map(i32::cast_unsigned).to_vec()
}

fn count<T>(all: &[T]) -> Vec<u32> {
    vec![all.len() as u32]
}

pub(super) fn answer(kind: u32, input: u64) -> Option<Result<Vec<u32>, NtStatus>> {
    if !(question::PROFILE_COUNT..=question::FILTER).contains(&kind) {
        return None;
    }
    Some(answered(kind, input))
}

fn answered(kind: u32, input: u64) -> Result<Vec<u32>, NtStatus> {
    let device = Device::current().ok_or(NtStatus::NOT_FOUND)?;
    let asked = || -> Result<_, NtStatus> {
        let mut asked = Fields::new(input);
        let identifier = identifier_at(asked.pointer()?)?;
        let description = Description::read(&mut asked)?;
        Ok((identifier, description, asked))
    };
    let coded = || -> Result<_, NtStatus> {
        let (identifier, description, _) = asked()?;
        Ok(profile_of(identifier).map(|profile| (profile, description)))
    };
    let raw =
        |coded: Option<(Profile, Description)>| coded.map_or(&[][..], |(profile, _)| ways(profile));
    Ok(match kind {
        question::PROFILE_COUNT => count(&profiles(device)),
        question::PROFILES => profiles(device).into_iter().flat_map(words_of).collect(),
        question::DECODED_COUNT => {
            let identifier = identifier_at(input)?;
            count(&decoded(device, wanted(identifier)))
        }
        question::DECODED => decoded(device, wanted(identifier_at(input)?)),
        question::BUFFER_COUNT => count(&buffers(coded()?)),
        question::BUFFERS => buffers(coded()?).concat(),
        question::CONFIGURATION_COUNT => count(raw(coded()?)),
        question::CONFIGURATIONS => {
            let configurations = raw(coded()?).iter().map(|raw| configuration(*raw));
            configurations.collect::<Vec<_>>().concat()
        }
        question::PROCESSOR_COUNT => vec![2],
        question::PROCESSORS => [WHOLE_PICTURES, FIELD_BY_FIELD].concat(),
        question::TARGET_COUNT => count(&TARGETS),
        question::TARGETS => TARGETS.to_vec(),
        question::OVERLAID_COUNT => count(&OVERLAID),
        question::OVERLAID => OVERLAID.to_vec(),
        question::PROCESSOR => {
            let (identifier, _, mut rest) = asked()?;
            processor(identifier == FIELD_BY_FIELD, rest.word()?)
        }
        question::TUNING => {
            let (_, _, mut rest) = asked()?;
            let [_, kind] = rest.words()?;
            tuning(kind)
        }
        _ => vec![0; 4],
    })
}

fn wanted(identifier: [u32; 4]) -> Option<(Profile, Description)> {
    let nothing = Description {
        size: [0; 2],
        format: 0,
    };
    profile_of(identifier).map(|profile| (profile, nothing))
}

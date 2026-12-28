use rikka_nt_video::{Bitstream, Picture, Profile, Request};
use rikka_sync::Mutex;

use super::copy::Decoded;
use super::decoder::{Decoder, Names};
use super::engine::Limits;
use crate::gpu::{Device, Error};

const NV12: u32 = 103;
const P010: u32 = 104;
const OPAQUE_420: u32 = 106;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Task {
    pub(crate) profile: Profile,
    pub(crate) format: u32,
    pub(crate) size: [u32; 2],
}

impl Task {
    fn is_deep(&self) -> bool {
        self.format == P010
    }

    fn makes_format(&self) -> bool {
        match self.profile {
            Profile::Av1 => matches!(self.format, NV12 | P010 | OPAQUE_420),
            profile if profile.is_deep() => self.format == P010,
            _ => matches!(self.format, NV12 | OPAQUE_420),
        }
    }

    pub(crate) fn limits(&self, device: &Device) -> Option<Limits> {
        let limits = limits(device, self.profile, self.is_deep())?;
        let [width, height] = self.size;
        let fits = width <= limits.most.width && height <= limits.most.height;
        (fits && self.makes_format()).then_some(limits)
    }

    pub(crate) fn coded_len(&self) -> u32 {
        const PAGE: u32 = 4096;
        const LEAST: u32 = 1 << 20;
        let [width, height] = self.size;
        let plain = width.saturating_mul(height) / 2 * 3;
        plain.max(LEAST).next_multiple_of(PAGE)
    }
}

pub(crate) const DESCRIPTION_LEN: u32 = 4096;
pub(crate) const SLICES_LEN: u32 = 1 << 20;

fn limits(device: &Device, profile: Profile, is_deep: bool) -> Option<Limits> {
    device.video.as_ref()?.limits(device.gpu, profile, is_deep)
}

pub(crate) fn profiles(device: &Device) -> Vec<Profile> {
    let is_known = |profile: &Profile| limits(device, *profile, false).is_some();
    Profile::ALL.into_iter().filter(is_known).collect()
}

pub(crate) const fn ways(profile: Profile) -> &'static [u32] {
    match profile {
        Profile::H264 => &[2, 1],
        _ => &[1],
    }
}

pub(crate) fn configuration(raw: u32) -> [u32; 25] {
    const NOT_ENCRYPTED: [u32; 4] = [0x1b81_bed0, 0x11d3_a0c7, 0xc000_84b9, 0xc573_2e4f];
    const LEAST_TARGETS: u32 = 3;
    const RAW_AT: usize = 12;
    let mut words = [0; 25];
    for identifier in words[..RAW_AT].as_chunks_mut().0 {
        *identifier = NOT_ENCRYPTED;
    }
    words[RAW_AT] = raw;
    words[24] = LEAST_TARGETS;
    words
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Given<'a> {
    pub(crate) parameters: Option<&'a [u8]>,
    pub(crate) matrices: Option<&'a [u8]>,
    pub(crate) slices: Option<&'a [u8]>,
    pub(crate) bitstream: Option<&'a [u8]>,
}

#[derive(Debug, Default)]
struct Assembled {
    parameters: Vec<u8>,
    matrices: Option<Vec<u8>>,
    bitstream: Bitstream,
}

#[derive(Debug)]
pub(crate) struct Feed {
    decoder: Mutex<Decoder>,
    profile: Profile,
    raw: u32,
    assembled: Mutex<Assembled>,
}

impl Feed {
    pub(crate) fn new(device: &'static Device, task: Task, raw: u32) -> Result<Self, Error> {
        let decoder = Decoder::new(device, task.profile, task.is_deep(), task.size)?;
        Ok(Self {
            decoder: Mutex::new(decoder),
            profile: task.profile,
            raw,
            assembled: Mutex::default(),
        })
    }

    pub(crate) fn begin(&self) {
        *self.assembled.lock() = Assembled::default();
    }

    pub(crate) fn take(&self, given: Given<'_>) {
        let assembled = &mut *self.assembled.lock();
        if let Some(parameters) = given.parameters {
            assembled.parameters = parameters.to_vec();
        }
        if let Some(matrices) = given.matrices {
            assembled.matrices = Some(matrices.to_vec());
        }
        if let (Some(slices), Some(data)) = (given.slices, given.bitstream) {
            let slicing = self.profile.slicing(self.raw);
            assembled.bitstream.add(slicing, slices, data);
        }
    }

    pub(crate) fn finish(&self, names: Option<Names>) -> Option<Decoded> {
        let assembled = std::mem::take(&mut *self.assembled.lock());
        let mut decoder = self.decoder.lock();
        decoder.rename(names);
        let request = Request {
            parameters: &assembled.parameters,
            matrices: assembled.matrices.as_deref(),
            bitstream: &assembled.bitstream,
        };
        let picture = {
            let known = |surface| decoder.known(surface);
            Picture::read(self.profile, request, &known)
        };
        let Some(picture) = picture.filter(|_| !assembled.bitstream.pieces.is_empty()) else {
            tracing::warn!(profile = ?self.profile, "picture cannot be decoded");
            return None;
        };
        decoder
            .decode(&picture, &assembled.bitstream)
            .inspect_err(|error| tracing::error!("failed to decode picture: {error}"))
            .ok()
    }
}

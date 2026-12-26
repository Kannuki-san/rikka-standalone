use std::ffi::CStr;
use std::fs;
use std::path::{Path, PathBuf};

use rikka_nt_graphics::{Light, screen};
use rikka_nt_kernel::subsystem::{User, Width, copy_out};

use crate::handles::{Display, PhysicalGpu, give};
use crate::machine::{Gpu, gpus};
use crate::status::{Answer, Status};
use crate::structures::{
    DisplayId, Edid, HdrCapabilities, HdrColor, Lent, ShortText, Structure, Version, short_text,
};

const NAME: &str = "\\\\.\\DISPLAY1";
const FIRST_ID: u32 = 0x8006_1080;

#[derive(Clone, Copy, Debug)]
enum Plug {
    Analog = 1,
    Hdmi = 4,
    Dvi = 5,
    Panel = 6,
    DisplayPort = 7,
    Unknown = -1,
}

impl Plug {
    fn named(name: &str) -> Self {
        match name {
            name if name.starts_with("HDMI") => Self::Hdmi,
            name if name.starts_with("DP") || name.starts_with("eDP") => Self::DisplayPort,
            name if name.starts_with("DVI") => Self::Dvi,
            name if name.starts_with("VGA") => Self::Analog,
            name if name.starts_with("LVDS") => Self::Panel,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug)]
struct Connector {
    index: u32,
    plug: Plug,
    folder: Option<PathBuf>,
}

fn says(folder: &Path, file: &str, wanted: &str) -> bool {
    fs::read_to_string(folder.join(file)).is_ok_and(|text| text.trim() == wanted)
}

impl Connector {
    fn of(gpu: &Gpu) -> Self {
        let cards = fs::read_dir(format!("/sys/bus/pci/devices/{}/drm", gpu.slot()));
        let folders = cards.into_iter().flatten().flatten();
        let mut connectors: Vec<_> = folders
            .filter_map(|card| fs::read_dir(card.path()).ok())
            .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
            .filter(|folder| folder.join("edid").exists())
            .collect();
        connectors.sort();
        let find = |file: &str, wanted: &str| {
            let mut places = connectors.iter();
            places.position(|folder| says(folder, file, wanted))
        };
        let Some(index) = find("enabled", "enabled").or_else(|| find("status", "connected")) else {
            return Self {
                index: 0,
                plug: Plug::Unknown,
                folder: None,
            };
        };
        let folder = connectors.swap_remove(index);
        let name = folder.file_name().and_then(|name| name.to_str());
        let name = name.and_then(|name| name.split_once('-'));
        Self {
            index: index as u32,
            plug: name.map_or(Plug::Unknown, |(_, name)| Plug::named(name)),
            folder: Some(folder),
        }
    }

    fn first() -> Result<Self, Status> {
        Ok(Self::of(Gpu::first()?))
    }

    fn with_id(id: u32) -> Result<Self, Status> {
        let connector = Self::first()?;
        if connector.id() == id {
            Ok(connector)
        } else {
            Err(Status::InvalidDisplayId)
        }
    }

    fn id(&self) -> u32 {
        FIRST_ID + self.index
    }

    fn output(&self) -> u32 {
        1 << self.index
    }

    fn description(&self) -> Result<Vec<u8>, Status> {
        let folder = self.folder.as_ref().ok_or(Status::DataNotFound)?;
        let description = fs::read(folder.join("edid")).unwrap_or_default();
        if description.is_empty() {
            return Err(Status::DataNotFound);
        }
        Ok(description)
    }
}

pub(crate) fn displays(index: u32, to: User<u64>) -> Answer {
    let gpu = Gpu::first()?;
    if index != 0 {
        return Err(Status::EndEnumeration);
    }
    give(Display::of(gpu).raw(), to)
}

pub(crate) fn unattached_displays(_index: u32, _to: User<u64>) -> Answer {
    gpus()?;
    Err(Status::EndEnumeration)
}

fn is_known_name(name: User<u8>) -> Result<bool, Status> {
    let given: ShortText = {
        let mut text = [0; 64];
        for (index, unit) in text.iter_mut().enumerate() {
            *unit = name.at(index).read()?;
            if *unit == 0 {
                break;
            }
        }
        text
    };
    let name = CStr::from_bytes_until_nul(&given).map_err(|_| Status::InvalidArgument)?;
    Ok(name.to_bytes().eq_ignore_ascii_case(NAME.as_bytes()))
}

pub(crate) fn display_named(name: User<u8>, to: User<u64>) -> Answer {
    let gpu = Gpu::first()?;
    if !is_known_name(name)? {
        return Err(Status::NvidiaDeviceNotFound);
    }
    give(Display::of(gpu).raw(), to)
}

pub(crate) fn name(display: Display, to: User<ShortText>) -> Answer {
    display.gpu()?;
    Ok(to.write(short_text(NAME))?)
}

pub(crate) fn output(display: Display, to: User<u32>) -> Answer {
    Ok(to.write(Connector::of(display.gpu()?).output())?)
}

pub(crate) fn id_of_name(name: User<u8>, to: User<u32>) -> Answer {
    let connector = Connector::first()?;
    if !is_known_name(name)? {
        return Err(Status::NvidiaDeviceNotFound);
    }
    Ok(to.write(connector.id())?)
}

pub(crate) fn primary_id(to: User<u32>) -> Answer {
    Ok(to.write(Connector::first()?.id())?)
}

fn shown_by(gpu: &Gpu) -> Option<Connector> {
    (gpu.index == 0).then(|| Connector::of(gpu))
}

pub(crate) fn outputs(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    let connector = shown_by(gpu.gpu()?);
    Ok(to.write(connector.map_or(0, |connector| connector.output()))?)
}

pub(crate) fn id_of_output(gpu: PhysicalGpu, output: u32, to: User<u32>) -> Answer {
    let connector = shown_by(gpu.gpu()?).filter(|connector| connector.output() == output);
    let connector = connector.ok_or(Status::InvalidArgument)?;
    Ok(to.write(connector.id())?)
}

pub(crate) fn gpu_and_output(id: u32, gpu: User<u64>, output: User<u32>) -> Answer {
    let connector = Connector::with_id(id)?;
    give(PhysicalGpu::of(Gpu::first()?).raw(), gpu)?;
    Ok(output.write(connector.output())?)
}

pub(crate) fn gpu_of_id(id: u32, to: User<u64>) -> Answer {
    Connector::with_id(id)?;
    give(PhysicalGpu::of(Gpu::first()?).raw(), to)
}

pub(crate) fn ids(gpu: PhysicalGpu, to: User<DisplayId>, count: User<u32>) -> Answer {
    const IS_ACTIVE: u32 = 1 << 2;
    const IS_VISIBLE: u32 = 1 << 4;
    const IS_CONNECTED: u32 = 1 << 6;
    const IS_PLUGGED_IN: u32 = 1 << 17;
    let connector = shown_by(gpu.gpu()?);
    let room = count.read()?;
    count.write(connector.is_some().into())?;
    let (Some(to), Some(connector)) = (to.given(), connector) else {
        return Ok(());
    };
    if room == 0 {
        return Err(Status::InsufficientBuffer);
    }
    let mut lent = Lent::take(to)?;
    lent.value.connector = connector.plug as i32 as u32;
    lent.value.id = connector.id();
    lent.value.flags = IS_ACTIVE | IS_VISIBLE | IS_CONNECTED | IS_PLUGGED_IN;
    lent.give_back()
}

pub(crate) fn connected_ids(
    gpu: PhysicalGpu,
    to: User<DisplayId>,
    count: User<u32>,
    _flags: u32,
) -> Answer {
    ids(gpu, to, count)
}

pub(crate) fn edid(gpu: PhysicalGpu, output: u32, to: User<Edid>) -> Answer {
    let connector = shown_by(gpu.gpu()?).ok_or(Status::DataNotFound)?;
    if !output.is_power_of_two() {
        return Err(Status::InvalidArgument);
    }
    let mut lent = Lent::take(to)?;
    if connector.output() != output {
        return Err(Status::DataNotFound);
    }
    let description = connector.description()?;
    let has_offset = lent.word() == Edid::VERSIONS[2].word();
    let offset = if has_offset { lent.value.offset } else { 0 };
    let part = description.get(offset as usize..).unwrap_or_default();
    let len = part.len().min(lent.value.data.len());
    lent.value.data = [0; 256];
    lent.value.data[..len].copy_from_slice(&part[..len]);
    lent.value.len = description.len() as u32;
    lent.give_back()
}

pub(crate) fn edid_of_id(id: u32, to: User<u32>, kind: User<u32>) -> Answer {
    const FROM_SCREEN: u32 = 5;
    const LENS: [[u16; 2]; 2] = [[12, 44], [24, 56]];
    let connector = Connector::with_id(id)?;
    let width = Width::of_process();
    let known = LENS[usize::from(width == Width::Wide)];
    let word = to.read()?;
    let mut versions = (1..).zip(known);
    if !versions.any(|(number, len)| Version { number, len }.word() == word) {
        return Err(Status::IncompatibleStructVersion);
    }
    let description = connector.description()?;
    let buffer = width.read(width.slot(to.address(), 1))?;
    let len_at = User::<u32>::new(width.slot(to.address(), 2));
    let room = len_at.read()? as usize;
    len_at.write(description.len() as u32)?;
    if let Some(kind) = kind.given() {
        kind.write(FROM_SCREEN)?;
    }
    if buffer == 0 {
        return Ok(());
    }
    if room < description.len() {
        return Err(Status::InsufficientBuffer);
    }
    Ok(copy_out(buffer, &description)?)
}

fn bright_light() -> Option<Light> {
    let light = screen()?.light();
    light.is_high.then_some(light)
}

fn mastering(light: &Light) -> [u16; 12] {
    const FIFTY_THOUSANDTHS: f32 = 50_000.0;
    const TEN_THOUSANDTHS: f32 = 10_000.0;
    let [red, green, blue, white] = light
        .primaries
        .map(|point| point.map(|value| (value * FIFTY_THOUSANDTHS) as u16));
    [
        red[0],
        red[1],
        green[0],
        green[1],
        blue[0],
        blue[1],
        white[0],
        white[1],
        light.brightest as u16,
        (light.darkest * TEN_THOUSANDTHS) as u16,
        light.brightest_all_over as u16,
        0,
    ]
}

pub(crate) fn hdr_capabilities(id: u32, to: User<HdrCapabilities>) -> Answer {
    const TAKES_HDR10: u32 = 1;
    Connector::with_id(id)?;
    let mut lent = Lent::take(to)?;
    let light = bright_light();
    lent.value = HdrCapabilities {
        word: lent.word(),
        flags: light.map_or(0, |_| TAKES_HDR10),
        descriptor: 0,
        display: light.map_or([0; 12], |light| mastering(&light)),
        dolby_vision: [0; 6],
        hdr10_plus: 0,
    };
    lent.give_back()
}

pub(crate) fn hdr_color(id: u32, to: User<HdrColor>) -> Answer {
    const GET: u32 = 0;
    const OFF: u32 = 0;
    const HDR10: u32 = 2;
    Connector::with_id(id)?;
    let mut lent = Lent::take(to)?;
    let light = bright_light();
    if lent.value.command != GET {
        return if lent.value.mode == OFF || light.is_some() {
            Ok(())
        } else {
            Err(Status::NotSupported)
        };
    }
    lent.value.mode = light.map_or(OFF, |_| HDR10);
    lent.value.mastering = [0; 12];
    lent.give_back()
}

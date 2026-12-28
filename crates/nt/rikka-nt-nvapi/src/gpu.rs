use std::fs;

use rikka_nt_graphics::AdapterDescription;
use rikka_nt_kernel::subsystem::{User, Width};
use rikka_nvml::{Clock, TemperatureSensor};

use crate::handles::{Display, LogicalGpu, PhysicalGpu, give, give_all};
use crate::machine::{Gpu, gpus};
use crate::status::{Answer, Status};
use crate::structures::{
    ArchInfo, ClockFrequencies, DynamicStates, Lent, MemoryInfo, PowerStates, Sensor, ShortText,
    ThermalSettings, Usages, Version, WideMemoryInfo, short_text,
};

const KILOBYTE: u64 = 1024;
const KILOHERTZ_IN_MEGAHERTZ: u32 = 1000;

const CLOCKS: [(u32, Clock); 3] = [(0, Clock::Graphics), (4, Clock::Memory), (8, Clock::Video)];

pub(crate) fn physical_gpus(to: User<u64>, count: User<u32>) -> Answer {
    let handles = gpus()?.iter().map(|gpu| PhysicalGpu::of(gpu).raw());
    give_all(handles, to, count)
}

pub(crate) fn logical_gpus(to: User<u64>, count: User<u32>) -> Answer {
    let handles = gpus()?.iter().map(|gpu| LogicalGpu::of(gpu).raw());
    give_all(handles, to, count)
}

pub(crate) fn physical_of_display(display: Display, to: User<u64>, count: User<u32>) -> Answer {
    let gpu = display.gpu()?;
    give_all([PhysicalGpu::of(gpu).raw()].into_iter(), to, count)
}

pub(crate) fn physical_of_logical(gpu: LogicalGpu, to: User<u64>, count: User<u32>) -> Answer {
    let gpu = gpu.gpu()?;
    give_all([PhysicalGpu::of(gpu).raw()].into_iter(), to, count)
}

pub(crate) fn logical_of_display(display: Display, to: User<u64>) -> Answer {
    give(LogicalGpu::of(display.gpu()?).raw(), to)
}

pub(crate) fn logical_of_physical(gpu: PhysicalGpu, to: User<u64>) -> Answer {
    give(LogicalGpu::of(gpu.gpu()?).raw(), to)
}

pub(crate) fn number(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    let [bus, device, _] = gpu.gpu()?.card.place;
    Ok(to.write(u32::from(bus) << 8 | u32::from(device) << 3)?)
}

pub(crate) fn physical_of_number(number: u32, to: User<u64>) -> Answer {
    let is_it = |gpu: &&Gpu| {
        let [bus, device, _] = gpu.card.place;
        number == u32::from(bus) << 8 | u32::from(device) << 3
    };
    let gpu = gpus()?.iter().find(is_it).ok_or(Status::InvalidArgument)?;
    give(PhysicalGpu::of(gpu).raw(), to)
}

pub(crate) fn full_name(gpu: PhysicalGpu, to: User<ShortText>) -> Answer {
    Ok(to.write(short_text(&gpu.gpu()?.card.name))?)
}

pub(crate) fn pci_identifiers(
    gpu: PhysicalGpu,
    device: User<u32>,
    subsystem: User<u32>,
    revision: User<u32>,
    external: User<u32>,
) -> Answer {
    let card = gpu.gpu()?.card;
    let pair = |high: u16, low: u16| u32::from(high) << 16 | u32::from(low);
    device.write(pair(card.device, card.vendor))?;
    subsystem.write(pair(card.subsystem, card.subsystem_vendor))?;
    revision.write(card.revision.into())?;
    Ok(external.write(card.device.into())?)
}

pub(crate) fn kind(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    const DISCRETE: u32 = 2;
    gpu.gpu()?;
    Ok(to.write(DISCRETE)?)
}

pub(crate) fn bus_kind(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    const PCI_EXPRESS: u32 = 3;
    gpu.gpu()?;
    Ok(to.write(PCI_EXPRESS)?)
}

pub(crate) fn bus(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    let [bus, _, _] = gpu.gpu()?.card.place;
    Ok(to.write(bus.into())?)
}

pub(crate) fn bus_slot(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    let [_, device, _] = gpu.gpu()?.card.place;
    Ok(to.write(device.into())?)
}

pub(crate) fn arch_info(gpu: PhysicalGpu, to: User<ArchInfo>) -> Answer {
    const FIRST_LETTER: u32 = 0xa0;
    const FIRST_REVISION: u32 = 0x10;
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    let chip = gpu.chip()?;
    lent.value.architecture = chip.architecture;
    lent.value.implementation = chip.implementation;
    let revision = u32::from(gpu.card.revision);
    lent.value.revision = revision
        .checked_sub(FIRST_LETTER)
        .map_or(u32::MAX, |number| FIRST_REVISION + number);
    lent.give_back()
}

pub(crate) fn firmware_version(gpu: PhysicalGpu, to: User<ShortText>) -> Answer {
    let version = gpu.gpu()?.device()?.vbios_version()?;
    Ok(to.write(short_text(&version))?)
}

pub(crate) fn core_count(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    Ok(to.write(gpu.gpu()?.device()?.num_cores()?)?)
}

pub(crate) fn memory_bus_width(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    Ok(to.write(gpu.gpu()?.device()?.memory_bus_width()?)?)
}

pub(crate) fn link_width(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    Ok(to.write(gpu.gpu()?.device()?.current_pcie_link_width()?)?)
}

struct Memory {
    total: u64,
    available: u64,
    free: u64,
    shared: u64,
}

fn shared_memory() -> u64 {
    let known = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kilobytes = known.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    });
    kilobytes.unwrap_or_default() * KILOBYTE / 4 * 3
}

fn memory_of(gpu: &Gpu) -> Result<Memory, Status> {
    let known = gpu.device()?.memory_info()?;
    Ok(Memory {
        total: known.total,
        available: known.total - known.reserved.min(known.total),
        free: known.free,
        shared: shared_memory(),
    })
}

pub(crate) fn memory_info(gpu: PhysicalGpu, to: User<MemoryInfo>) -> Answer {
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    let memory = memory_of(gpu)?;
    let kilobytes = |bytes: u64| (bytes / KILOBYTE) as u32;
    lent.value = MemoryInfo {
        word: lent.word(),
        dedicated: kilobytes(memory.total),
        available: kilobytes(memory.available),
        system: 0,
        shared: kilobytes(memory.shared),
        free: kilobytes(memory.free),
        evicted: 0,
        eviction_count: 0,
    };
    lent.give_back()
}

pub(crate) fn wide_memory_info(gpu: PhysicalGpu, to: User<WideMemoryInfo>) -> Answer {
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    let memory = memory_of(gpu)?;
    lent.value = WideMemoryInfo {
        word: lent.word(),
        padding: 0,
        dedicated: memory.total,
        available: memory.available,
        system: 0,
        shared: memory.shared,
        free: memory.free,
        evicted: 0,
        eviction_count: 0,
        promoted: 0,
        promotion_count: 0,
    };
    lent.give_back()
}

pub(crate) fn own_memory(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    let memory = memory_of(gpu.gpu()?)?;
    Ok(to.write((memory.total / KILOBYTE) as u32)?)
}

pub(crate) fn all_memory(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    let memory = memory_of(gpu.gpu()?)?;
    Ok(to.write(((memory.total + memory.shared) / KILOBYTE) as u32)?)
}

pub(crate) fn thermal_settings(gpu: PhysicalGpu, index: u32, to: User<ThermalSettings>) -> Answer {
    const ALL: u32 = 15;
    const INTERNAL: i32 = 1;
    const CORE: i32 = 1;
    const HIGHEST: i32 = 127;
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    if index != 0 && index != ALL {
        return Err(Status::InvalidArgument);
    }
    let degrees = gpu.device()?.temperature(TemperatureSensor::Gpu)?;
    lent.value.count = 1;
    lent.value.sensors[0] = Sensor {
        controller: INTERNAL,
        lowest: 0,
        highest: HIGHEST,
        current: degrees as i32,
        target: CORE,
    };
    lent.give_back()
}

fn load_of(gpu: &Gpu) -> Result<[u32; 4], Status> {
    let device = gpu.device()?;
    let rates = device.utilization_rates()?;
    let video = device.decoder_utilization().map(|video| video.utilization);
    Ok([rates.gpu, rates.memory, video.unwrap_or_default(), 0])
}

pub(crate) fn dynamic_states(gpu: PhysicalGpu, to: User<DynamicStates>) -> Answer {
    const IS_DYNAMIC: u32 = 1;
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    lent.value.flags = IS_DYNAMIC;
    lent.value.engines = [[0; 2]; 8];
    for (engine, share) in lent.value.engines.iter_mut().zip(load_of(gpu)?) {
        *engine = [1, share];
    }
    lent.give_back()
}

pub(crate) fn usages(gpu: PhysicalGpu, to: User<Usages>) -> Answer {
    const FIRST: usize = 2;
    const STEP: usize = 4;
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    lent.value.shares = [0; 33];
    let places = lent.value.shares.iter_mut().skip(FIRST).step_by(STEP);
    for (place, share) in places.zip(load_of(gpu)?) {
        *place = share;
    }
    lent.give_back()
}

pub(crate) fn performance_state(gpu: PhysicalGpu, to: User<u32>) -> Answer {
    let state = gpu.gpu()?.device()?.performance_state()?;
    Ok(to.write(state.as_c())?)
}

pub(crate) fn power_states(gpu: PhysicalGpu, to: User<PowerStates>) -> Answer {
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    let device = gpu.device()?;
    let known = device.supported_performance_states()?;
    let word = lent.word();
    lent.value = unsafe { std::mem::zeroed() };
    lent.value.word = word;
    lent.value.count = known.len().min(lent.value.states.len()) as u32;
    lent.value.clock_count = CLOCKS.len() as u32;
    for (state, known) in lent.value.states.iter_mut().zip(known) {
        state.number = known.as_c();
        for (place, (number, clock)) in state.clocks.iter_mut().zip(CLOCKS) {
            let range = device.min_max_clock_of_pstate(clock, known);
            let (lowest, highest) = range.unwrap_or_default();
            place.clock = number;
            place.is_range = 1;
            place.lowest = lowest * KILOHERTZ_IN_MEGAHERTZ;
            place.highest = highest * KILOHERTZ_IN_MEGAHERTZ;
        }
    }
    lent.give_back()
}

pub(crate) fn clock_frequencies(gpu: PhysicalGpu, to: User<ClockFrequencies>) -> Answer {
    const KIND_MASK: u32 = 0xf;
    const CURRENT: u32 = 0;
    const BASE: u32 = 1;
    const BOOST: u32 = 2;
    const ONLY_CURRENT: Version = Version {
        number: 1,
        len: 264,
    };
    let gpu = gpu.gpu()?;
    let mut lent = Lent::take(to)?;
    let device = gpu.device()?;
    let kind = if lent.word() == ONLY_CURRENT.word() {
        CURRENT
    } else {
        lent.value.kind & KIND_MASK
    };
    lent.value.clocks = [[0; 2]; 32];
    for (place, clock) in CLOCKS {
        let megahertz = match kind {
            CURRENT => device.clock_info(clock),
            BASE => device.default_applications_clock(clock),
            BOOST => device
                .max_customer_boost_clock(clock)
                .or_else(|_| device.max_clock_info(clock)),
            _ => return Err(Status::InvalidArgument),
        };
        if let Ok(megahertz) = megahertz {
            lent.value.clocks[place as usize] = [1, megahertz * KILOHERTZ_IN_MEGAHERTZ];
        }
    }
    if lent.value.clocks.iter().all(|[is_there, _]| *is_there == 0) {
        return Err(Status::NotSupported);
    }
    lent.give_back()
}

fn adapter_of(gpu: &Gpu) -> Result<[u32; 2], Status> {
    let drawing = AdapterDescription::current().ok_or(Status::NotSupported)?;
    let is_it = drawing.vendor == u32::from(gpu.card.vendor)
        && drawing.device == u32::from(gpu.card.device);
    is_it
        .then_some(AdapterDescription::IDENTIFIER)
        .ok_or(Status::NotSupported)
}

pub(crate) fn adapter(gpu: PhysicalGpu, to: User<[u32; 2]>) -> Answer {
    Ok(to.write(adapter_of(gpu.gpu()?)?)?)
}

pub(crate) fn logical_info(gpu: LogicalGpu, to: User<u32>) -> Answer {
    const SLOT_COUNT: u16 = 3 + 64;
    const RESERVED_LEN: u16 = 32;
    let gpu = gpu.gpu()?;
    let width = Width::of_process();
    let place = |index| width.slot(to.address(), index);
    let len = SLOT_COUNT * width.slot(0, 1) as u16 + RESERVED_LEN;
    if to.read()? != (Version { number: 1, len }).word() {
        return Err(Status::IncompatibleStructVersion);
    }
    User::new(width.read(place(1))?).write(adapter_of(gpu)?)?;
    let own = [PhysicalGpu::of(gpu).raw()];
    give_all(own.into_iter(), User::new(place(3)), User::new(place(2)))
}

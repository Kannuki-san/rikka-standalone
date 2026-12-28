use std::collections::BTreeMap;

use ash::vk;
use rikka_nt_abi::{NtStatus, Plain};
use rikka_nt_kernel::subsystem::User;
use rikka_sync::Mutex;

use crate::driver::d3d12::addresses;
use crate::driver::d3d12::device::Owner;
use crate::driver::d3d12::list::{EVERYTHING, ListSlot, Recording, record};
use crate::gpu::{Device, Error, Format, RayCommands};
use crate::kmt::structures;

structures! {
    Inputs {
        kind: u32,
        flags: u32,
        count: u32,
        layout: u32,
        descriptions: u64,
    }
    Build {
        to: u64,
        inputs: Inputs,
        from: u64,
        scratch: u64,
        measure_count: u32,
        padding: u32,
        measures: u64,
    }
    Geometry {
        kind: u32,
        flags: u32,
    }
    Triangles {
        transform: u64,
        index_format: u32,
        vertex_format: u32,
        index_count: u32,
        vertex_count: u32,
        indices: u64,
        vertices: u64,
        vertex_stride: u64,
    }
    Boxes {
        count: u64,
        start: u64,
        stride: u64,
    }
    Sizes {
        result: u64,
        scratch: u64,
        update_scratch: u64,
    }
    Measure {
        to: u64,
        kind: u32,
        end: u32,
    }
    MeasureAll {
        measure: Measure,
        count: u32,
        padding: u32,
        structures: u64,
    }
    Copy {
        to: u64,
        from: u64,
        mode: u32,
        end: u32,
    }
}

const GEOMETRY_LEN: u64 = 56;
const _: () = assert!(size_of::<Triangles>() + size_of::<Geometry>() == GEOMETRY_LEN as usize);
const _: () = assert!(size_of::<Build>() == 64);

static KNOWN: Mutex<BTreeMap<u64, vk::AccelerationStructureKHR>> = Mutex::new(BTreeMap::new());

fn at(rays: &RayCommands, address: u64) -> Result<vk::AccelerationStructureKHR, Error> {
    let mut known = KNOWN.lock();
    if let Some(known) = known.get(&address) {
        return Ok(*known);
    }
    let missing = Error::Call(vk::Result::ERROR_INVALID_OPAQUE_CAPTURE_ADDRESS);
    let (buffer, offset, len) = addresses::rest(address).ok_or(missing)?;
    let information = vk::AccelerationStructureCreateInfoKHR::default()
        .buffer(buffer)
        .offset(offset)
        .size(len)
        .ty(vk::AccelerationStructureTypeKHR::GENERIC);
    let made = unsafe {
        rays.structures
            .create_acceleration_structure(&information, None)?
    };
    let information =
        vk::AccelerationStructureDeviceAddressInfoKHR::default().acceleration_structure(made);
    let own = unsafe {
        rays.structures
            .get_acceleration_structure_device_address(&information)
    };
    if own != address {
        tracing::error!(address, own, "structure is not where its memory is");
    }
    known.insert(address, made);
    Ok(made)
}

pub(in crate::driver::d3d12) fn forget(device: &Device, start: u64, len: u64) {
    let Some(rays) = &device.rays else {
        return;
    };
    let mut known = KNOWN.lock();
    let gone: Vec<_> = known
        .range(start..start + len)
        .map(|(address, _)| *address)
        .collect();
    for address in gone {
        if let Some(structure) = known.remove(&address) {
            unsafe {
                rays.structures
                    .destroy_acceleration_structure(structure, None);
            }
        }
    }
}

const TOP: u32 = 0;
const OF_POINTERS: u32 = 1;
const UPDATES: u32 = 0x20;

struct Described {
    level: vk::AccelerationStructureTypeKHR,
    flags: vk::BuildAccelerationStructureFlagsKHR,
    mode: vk::BuildAccelerationStructureModeKHR,
    geometries: Vec<vk::AccelerationStructureGeometryKHR<'static>>,
    counts: Vec<u32>,
}

unsafe impl Send for Described {}
unsafe impl Sync for Described {}

fn address_of(device_address: u64) -> vk::DeviceOrHostAddressConstKHR {
    vk::DeviceOrHostAddressConstKHR { device_address }
}

impl Triangles {
    fn describe(&self) -> (vk::AccelerationStructureGeometryDataKHR<'static>, u32) {
        const CORNERS: u32 = 3;
        const R32_UINT: u32 = 42;
        const R16_UINT: u32 = 57;
        let (index_type, corners) = match self.index_format {
            R32_UINT => (vk::IndexType::UINT32, self.index_count),
            R16_UINT => (vk::IndexType::UINT16, self.index_count),
            _ => (vk::IndexType::NONE_KHR, self.vertex_count),
        };
        let format = Format::color(self.vertex_format);
        let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::default()
            .vertex_format(format.map_or(vk::Format::R32G32B32_SFLOAT, |format| format.raw))
            .vertex_data(address_of(self.vertices))
            .vertex_stride(self.vertex_stride)
            .max_vertex(self.vertex_count.saturating_sub(1))
            .index_type(index_type)
            .index_data(address_of(self.indices))
            .transform_data(address_of(self.transform));
        (
            vk::AccelerationStructureGeometryDataKHR { triangles },
            corners / CORNERS,
        )
    }
}

impl Boxes {
    fn describe(&self) -> (vk::AccelerationStructureGeometryDataKHR<'static>, u32) {
        let aabbs = vk::AccelerationStructureGeometryAabbsDataKHR::default()
            .data(address_of(self.start))
            .stride(self.stride);
        (
            vk::AccelerationStructureGeometryDataKHR { aabbs },
            self.count as u32,
        )
    }
}

impl Described {
    fn read(inputs: &Inputs) -> Result<Self, NtStatus> {
        const BOXES: u32 = 1;
        let is_top = inputs.kind == TOP;
        let mut described = Self {
            level: if is_top {
                vk::AccelerationStructureTypeKHR::TOP_LEVEL
            } else {
                vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL
            },
            flags: vk::BuildAccelerationStructureFlagsKHR::from_raw(inputs.flags & !UPDATES),
            mode: if inputs.flags & UPDATES == 0 {
                vk::BuildAccelerationStructureModeKHR::BUILD
            } else {
                vk::BuildAccelerationStructureModeKHR::UPDATE
            },
            geometries: Vec::new(),
            counts: Vec::new(),
        };
        let is_of_pointers = inputs.layout == OF_POINTERS;
        if is_top {
            let instances = vk::AccelerationStructureGeometryInstancesDataKHR::default()
                .array_of_pointers(is_of_pointers)
                .data(address_of(inputs.descriptions));
            let geometry = vk::AccelerationStructureGeometryKHR::default()
                .geometry_type(vk::GeometryTypeKHR::INSTANCES)
                .geometry(vk::AccelerationStructureGeometryDataKHR { instances });
            described.geometries.push(geometry);
            described.counts.push(inputs.count);
            return Ok(described);
        }
        for index in 0..inputs.count as usize {
            let at = if is_of_pointers {
                User::<u64>::new(inputs.descriptions).at(index).read()?
            } else {
                inputs.descriptions + index as u64 * GEOMETRY_LEN
            };
            let geometry = User::<Geometry>::new(at).read()?;
            let rest = at + size_of::<Geometry>() as u64;
            let (kind, (data, count)) = if geometry.kind == BOXES {
                let boxes = User::<Boxes>::new(rest).read()?;
                (vk::GeometryTypeKHR::AABBS, boxes.describe())
            } else {
                let triangles = User::<Triangles>::new(rest).read()?;
                (vk::GeometryTypeKHR::TRIANGLES, triangles.describe())
            };
            described.geometries.push(
                vk::AccelerationStructureGeometryKHR::default()
                    .geometry_type(kind)
                    .geometry(data)
                    .flags(vk::GeometryFlagsKHR::from_raw(geometry.flags)),
            );
            described.counts.push(count);
        }
        Ok(described)
    }

    fn information(&self) -> vk::AccelerationStructureBuildGeometryInfoKHR<'_> {
        vk::AccelerationStructureBuildGeometryInfoKHR::default()
            .ty(self.level)
            .flags(self.flags)
            .mode(self.mode)
            .geometries(&self.geometries)
    }
}

pub(in crate::driver::d3d12) fn sizes(owner: Owner, inputs: User<Inputs>, to: User<Sizes>) {
    const ALIGNMENT: u64 = 256;
    let found = || {
        let rays = owner.get()?.gpu.rays.as_ref()?;
        let mut described = Described::read(&inputs.read().ok()?).ok()?;
        described.mode = vk::BuildAccelerationStructureModeKHR::BUILD;
        let mut sizes = vk::AccelerationStructureBuildSizesInfoKHR::default();
        unsafe {
            rays.structures.get_acceleration_structure_build_sizes(
                vk::AccelerationStructureBuildTypeKHR::DEVICE,
                &described.information(),
                &described.counts,
                &mut sizes,
            );
        }
        let aligned = |len: u64| len.next_multiple_of(ALIGNMENT);
        Some(Sizes {
            result: aligned(sizes.acceleration_structure_size),
            scratch: aligned(sizes.build_scratch_size),
            update_scratch: aligned(sizes.update_scratch_size),
        })
    };
    let _ = to.write(found().unwrap_or(Sizes {
        result: 0,
        scratch: 0,
        update_scratch: 0,
    }));
}

fn read_all<T: Plain>(at: u64, count: u32) -> Vec<T> {
    let from = User::<T>::new(at);
    (0..count as usize)
        .map_while(|index| from.at(index).read().ok())
        .collect()
}

pub(in crate::driver::d3d12) fn build(slot: ListSlot, request: User<Build>) {
    let Ok(asked) = request.read() else {
        return;
    };
    let Ok(described) = Described::read(&asked.inputs) else {
        return;
    };
    let measures = read_all::<Measure>(asked.measures, asked.measure_count);
    record(slot, move |recording| {
        let device = recording.device;
        let Some(rays) = &device.rays else {
            return Ok(());
        };
        recording.stop_drawing();
        let to = at(rays, asked.to)?;
        let mut information = described
            .information()
            .dst_acceleration_structure(to)
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: asked.scratch,
            });
        if described.mode == vk::BuildAccelerationStructureModeKHR::UPDATE {
            information = information.src_acceleration_structure(at(rays, asked.from)?);
        }
        let ranges: Vec<_> = described
            .counts
            .iter()
            .map(|count| {
                vk::AccelerationStructureBuildRangeInfoKHR::default().primitive_count(*count)
            })
            .collect();
        unsafe {
            rays.structures.cmd_build_acceleration_structures(
                recording.commands,
                &[information],
                &[&ranges],
            );
        }
        if !measures.is_empty() {
            recording.barrier(EVERYTHING);
        }
        for asked_measure in &measures {
            write_measures(recording, rays, asked_measure, &[to])?;
        }
        Ok(())
    });
}

mod measured {
    pub(super) const COMPACTED_LEN: u32 = 0;
    pub(super) const SERIALIZED_LEN: u32 = 2;
    pub(super) const LEN: u32 = 3;
}

fn write_measures(
    recording: &mut Recording,
    rays: &RayCommands,
    asked: &Measure,
    structures: &[vk::AccelerationStructureKHR],
) -> Result<(), Error> {
    const WORD_LEN: u64 = 8;
    let Some((buffer, offset)) = addresses::find(asked.to) else {
        return Ok(());
    };
    let device = recording.device;
    let commands = recording.commands;
    let count = structures.len() as u32;
    let kinds: &[vk::QueryType] = match asked.kind {
        measured::COMPACTED_LEN => &[vk::QueryType::ACCELERATION_STRUCTURE_COMPACTED_SIZE_KHR],
        measured::SERIALIZED_LEN => &[
            vk::QueryType::ACCELERATION_STRUCTURE_SERIALIZATION_SIZE_KHR,
            vk::QueryType::ACCELERATION_STRUCTURE_SERIALIZATION_BOTTOM_LEVEL_POINTERS_KHR,
        ],
        measured::LEN => &[vk::QueryType::ACCELERATION_STRUCTURE_SIZE_KHR],
        _ => {
            let len = u64::from(count) * WORD_LEN;
            unsafe {
                device.raw.cmd_fill_buffer(commands, buffer, offset, len, 0);
            }
            recording.barrier(EVERYTHING);
            return Ok(());
        }
    };
    let stride = kinds.len() as u64 * WORD_LEN;
    for (place, kind) in (0u64..).zip(kinds) {
        let (pool, first) = recording.pool.measures(device, *kind, count)?;
        let flags = vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT;
        let at = offset + place * WORD_LEN;
        unsafe {
            device
                .raw
                .cmd_reset_query_pool(commands, pool, first, count);
            rays.structures
                .cmd_write_acceleration_structures_properties(
                    commands, structures, *kind, pool, first,
                );
            device.raw.cmd_copy_query_pool_results(
                commands, pool, first, count, buffer, at, stride, flags,
            );
        }
    }
    recording.barrier(EVERYTHING);
    Ok(())
}

pub(in crate::driver::d3d12) fn measure(slot: ListSlot, request: User<MeasureAll>) {
    let Ok(asked) = request.read() else {
        return;
    };
    let structures = read_all::<u64>(asked.structures, asked.count);
    record(slot, move |recording| {
        let device = recording.device;
        let Some(rays) = &device.rays else {
            return Ok(());
        };
        recording.stop_drawing();
        let structures = structures
            .iter()
            .map(|address| at(rays, *address))
            .collect::<Result<Vec<_>, _>>()?;
        write_measures(recording, rays, &asked.measure, &structures)
    });
}

pub(in crate::driver::d3d12) fn copy(slot: ListSlot, request: User<Copy>) {
    const COMPACTS: u32 = 1;
    const SERIALIZES: u32 = 3;
    const RESTORES: u32 = 4;
    let Ok(asked) = request.read() else {
        return;
    };
    record(slot, move |recording| {
        let device = recording.device;
        let Some(rays) = &device.rays else {
            return Ok(());
        };
        recording.stop_drawing();
        let commands = recording.commands;
        match asked.mode {
            SERIALIZES => {
                let information = vk::CopyAccelerationStructureToMemoryInfoKHR::default()
                    .src(at(rays, asked.from)?)
                    .dst(vk::DeviceOrHostAddressKHR {
                        device_address: asked.to,
                    })
                    .mode(vk::CopyAccelerationStructureModeKHR::SERIALIZE);
                unsafe {
                    rays.structures
                        .cmd_copy_acceleration_structure_to_memory(commands, &information);
                }
            }
            RESTORES => {
                let information = vk::CopyMemoryToAccelerationStructureInfoKHR::default()
                    .src(address_of(asked.from))
                    .dst(at(rays, asked.to)?)
                    .mode(vk::CopyAccelerationStructureModeKHR::DESERIALIZE);
                unsafe {
                    rays.structures
                        .cmd_copy_memory_to_acceleration_structure(commands, &information);
                }
            }
            mode => {
                let information = vk::CopyAccelerationStructureInfoKHR::default()
                    .src(at(rays, asked.from)?)
                    .dst(at(rays, asked.to)?)
                    .mode(if mode == COMPACTS {
                        vk::CopyAccelerationStructureModeKHR::COMPACT
                    } else {
                        vk::CopyAccelerationStructureModeKHR::CLONE
                    });
                unsafe {
                    rays.structures
                        .cmd_copy_acceleration_structure(commands, &information);
                }
            }
        }
        Ok(())
    });
}

pub(in crate::driver::d3d12) fn check_origin(
    owner: Owner,
    _kind: u32,
    identifier: User<[u8; 32]>,
) -> u32 {
    const COMPATIBLE: u32 = 0;
    const UNRECOGNIZED: u32 = 2;
    const INCOMPATIBLE_VERSION: u32 = 3;
    let found = || {
        let rays = owner.get()?.gpu.rays.as_ref()?;
        let identifier = identifier.read().ok()?;
        let version = vk::AccelerationStructureVersionInfoKHR::default().version_data(&identifier);
        Some(unsafe {
            rays.structures
                .get_device_acceleration_structure_compatibility(&version)
        })
    };
    match found() {
        Some(vk::AccelerationStructureCompatibilityKHR::COMPATIBLE) => COMPATIBLE,
        Some(_) => INCOMPATIBLE_VERSION,
        None => UNRECOGNIZED,
    }
}

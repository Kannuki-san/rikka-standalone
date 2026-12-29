#[cfg(unix)]
use rikka_gpu_drivers::{Adapter, AdapterKind, PciAddress, Selection};
use rikka_vulkan::{Instance, vk};
use vk::Extension;

use crate::core::caps::{Features, REQUIRED_EXTENSIONS, counts_ballots};
#[cfg(unix)]
use crate::core::dmabuf_support::{self, DmabufSupport, DrmNodeIds};
use crate::core::fault;
use crate::core::instance::VulkanInstance;
use crate::error::{Error, Result};
#[cfg(windows)]
use crate::win32;

use super::RenderDevice;
use super::request::DeviceRequest;
#[cfg(unix)]
use super::request::DrmNode;

#[cfg(windows)]
const PREFERRED_SCORE: u32 = 1000;

#[cfg(windows)]
const PRESENTS_SCORE: u32 = 10_000;

pub(super) struct Candidate {
    pub(super) physical: vk::PhysicalDevice,
    pub(super) queue_family: u32,
    pub(super) queue_count: u32,
    #[cfg(windows)]
    score: u32,
    #[cfg(unix)]
    adapter: Adapter,
    pub(super) name: String,
    #[cfg(unix)]
    pub(super) dmabuf: Option<DmabufSupport>,
    #[cfg(unix)]
    pub(super) drm_nodes: Option<DrmNodeIds>,
    #[cfg(windows)]
    pub(super) presentation: Option<win32::Presentation>,
    #[cfg(windows)]
    luid: Option<[u8; 8]>,
    pub(super) features: Features,
    pub(super) extensions: vk::ExtensionSet,
    pub(super) faults: bool,
}

#[cfg(windows)]
impl Candidate {
    fn ranked_by(mut self, preferred: Option<[u8; 8]>) -> Self {
        if preferred.is_some() && self.luid == preferred {
            self.score += PREFERRED_SCORE;
        }
        if self.presentation.is_some() {
            self.score += PRESENTS_SCORE;
        }
        self
    }
}

pub(super) fn supports_pageable_memory(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> bool {
    if !offered.contains_all(&[
        Extension::ExtMemoryPriority,
        Extension::ExtPageableDeviceLocalMemory,
    ]) {
        return false;
    }
    let mut priority = vk::PhysicalDeviceMemoryPriorityFeaturesEXT::default();
    let mut pageable = vk::PhysicalDevicePageableDeviceLocalMemoryFeaturesEXT::default();
    let mut features = vk::PhysicalDeviceFeatures2::default()
        .push_next(&mut priority)
        .push_next(&mut pageable);
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    priority.memory_priority.get() && pageable.pageable_device_local_memory.get()
}

pub(super) fn unifies_image_layouts(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> bool {
    if !offered.contains(Extension::KhrUnifiedImageLayouts) {
        return false;
    }
    let mut unified = vk::PhysicalDeviceUnifiedImageLayoutsFeaturesKHR::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut unified);
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    unified.unified_image_layouts.get()
}

impl RenderDevice {
    pub(super) fn pick_physical_device(
        instance: &VulkanInstance,
        request: DeviceRequest,
    ) -> Result<Candidate> {
        let physical_devices = unsafe { instance.handle().enumerate_physical_devices()? };

        let mut usable = Vec::new();
        let mut rejections = Vec::new();
        #[cfg(windows)]
        let preferred = win32::preferred_adapter();
        for physical in physical_devices {
            match Self::evaluate(instance.handle(), physical, request) {
                Ok(candidate) => {
                    #[cfg(windows)]
                    let candidate = candidate.ranked_by(preferred);
                    usable.push(candidate);
                }
                Err(reason) => rejections.push(reason),
            }
        }

        if usable.is_empty() {
            return Err(Error::NoSuitableDevice(match rejections.is_empty() {
                true => "no Vulkan devices found".to_owned(),
                false => rejections.join("; "),
            }));
        }
        choose_among(usable, request)
    }

    #[cfg_attr(
        windows,
        expect(unused_variables, reason = "only DRM requests constrain the device")
    )]
    fn evaluate(
        instance: &Instance,
        physical: vk::PhysicalDevice,
        request: DeviceRequest,
    ) -> std::result::Result<Candidate, String> {
        let properties = unsafe { instance.device_properties(physical) };
        let name = properties.device_name().to_string_lossy().into_owned();

        if properties.api_version < vk::API_VERSION_1_4 {
            let (major, minor) = vk::version_parts(properties.api_version);
            return Err(format!(
                "{name}: its driver has Vulkan {major}.{minor}, not 1.4"
            ));
        }
        let extensions = unsafe { instance.device_extensions(physical) }
            .map_err(|error| format!("{name}: failed to list device extensions: {error}"))?;
        let absent = REQUIRED_EXTENSIONS
            .into_iter()
            .filter(|extension| !extensions.contains(*extension))
            .map(|extension| extension.name().to_string_lossy());
        let absent: Vec<_> = absent.collect();
        if !absent.is_empty() {
            return Err(format!("{name}: its driver lacks {}", absent.join(", ")));
        }

        let features = Features::offered(instance, physical);
        let mut missing = Features::required().missing_from(&features);
        if !counts_ballots(instance, physical) {
            missing.push("subgroup ballots in compute shaders");
        }
        if !missing.is_empty() {
            return Err(format!("{name}: missing {}", missing.join(", ")));
        }

        let families = unsafe { instance.device_queue_families(physical) };
        let (queue_family, family) = (0u32..)
            .zip(families)
            .find(|(_, family)| family.queue_flags.contains(vk::QueueFlags::GRAPHICS))
            .ok_or_else(|| format!("{name}: no graphics queue"))?;

        #[cfg(unix)]
        let drm_nodes = dmabuf_support::drm_nodes(instance, physical, &extensions);
        #[cfg(unix)]
        let dmabuf = dmabuf_support::probe(instance, physical, &extensions);
        #[cfg(unix)]
        if let DrmNode::Required(requested) = request.drm_node {
            let Some(nodes) = drm_nodes else {
                return Err(format!("{name}: VK_EXT_physical_device_drm not supported"));
            };
            if !nodes.matches(requested) {
                return Err(format!("{name}: not the requested DRM device"));
            }
            if dmabuf.is_none() {
                return Err(format!("{name}: cannot import dmabufs"));
            }
        }

        #[cfg(unix)]
        let adapter = Adapter {
            vendor: properties.vendor_id,
            device: properties.device_id,
            kind: adapter_kind(properties.device_type),
            pci: pci_address(instance, physical, &extensions),
            presents: match request.drm_node {
                DrmNode::PresentedBy(node) => drm_nodes.is_some_and(|nodes| nodes.matches(node)),
                DrmNode::Any | DrmNode::Required(_) => false,
            },
        };

        Ok(Candidate {
            physical,
            queue_family,
            queue_count: family.queue_count,
            #[cfg(windows)]
            score: match properties.device_type {
                vk::PhysicalDeviceType::DISCRETE_GPU => 100,
                vk::PhysicalDeviceType::INTEGRATED_GPU => 50,
                vk::PhysicalDeviceType::VIRTUAL_GPU => 25,
                _ => 10,
            },
            #[cfg(unix)]
            adapter,
            name,
            #[cfg(unix)]
            dmabuf,
            #[cfg(unix)]
            drm_nodes,
            #[cfg(windows)]
            presentation: win32::Presentation::probe(instance, physical, queue_family, &extensions),
            #[cfg(windows)]
            luid: win32::adapter_luid(instance, physical),
            features,
            faults: fault::supported(instance, physical, &extensions),
            extensions,
        })
    }
}

#[cfg(unix)]
fn choose_among(mut usable: Vec<Candidate>, request: DeviceRequest) -> Result<Candidate> {
    let selection = match request.drm_node {
        DrmNode::Required(_) => Selection::default(),
        DrmNode::Any | DrmNode::PresentedBy(_) => Selection::from_env(),
    };
    let adapters: Vec<Adapter> = usable.iter().map(|candidate| candidate.adapter).collect();
    let chosen = rikka_gpu_drivers::choose(&adapters, &selection)
        .map_err(|refusal| Error::NoSuitableDevice(refusal.to_string()))?;
    let candidate = usable.swap_remove(chosen.index);
    tracing::info!("selected GPU: {} ({})", candidate.name, chosen.reason);
    Ok(candidate)
}

#[cfg(windows)]
fn choose_among(usable: Vec<Candidate>, _request: DeviceRequest) -> Result<Candidate> {
    let candidate = usable
        .into_iter()
        .reduce(|best, candidate| match candidate.score > best.score {
            true => candidate,
            false => best,
        })
        .ok_or_else(|| Error::NoSuitableDevice("no usable GPU".to_owned()))?;
    tracing::info!("selected GPU: {}", candidate.name);
    Ok(candidate)
}

#[cfg(unix)]
fn adapter_kind(device_type: vk::PhysicalDeviceType) -> AdapterKind {
    match device_type {
        vk::PhysicalDeviceType::DISCRETE_GPU => AdapterKind::Discrete,
        vk::PhysicalDeviceType::INTEGRATED_GPU => AdapterKind::Integrated,
        vk::PhysicalDeviceType::VIRTUAL_GPU => AdapterKind::Virtual,
        vk::PhysicalDeviceType::CPU => AdapterKind::Cpu,
        _ => AdapterKind::Other,
    }
}

#[cfg(unix)]
fn pci_address(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    extensions: &vk::ExtensionSet,
) -> Option<PciAddress> {
    if !extensions.contains(Extension::ExtPciBusInfo) {
        return None;
    }
    let mut bus = vk::PhysicalDevicePCIBusInfoPropertiesEXT::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut bus);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    Some(PciAddress {
        domain: bus.pci_domain,
        bus: bus.pci_bus,
        device: bus.pci_device,
        function: bus.pci_function,
    })
}

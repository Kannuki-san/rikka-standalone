use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rikka_vulkan::{Device, Instance, vk};

const COLLECTED_WITHIN: Duration = Duration::from_secs(1);

pub(crate) fn supported(
    instance: &Instance,
    physical: vk::PhysicalDevice,
    offered: &vk::ExtensionSet,
) -> bool {
    if !offered.contains(vk::Extension::KhrDeviceFault) {
        return false;
    }
    let mut fault = vk::PhysicalDeviceFaultFeaturesKHR::default();
    let mut features = vk::PhysicalDeviceFeatures2::default().push_next(&mut fault);
    unsafe { instance.get_physical_device_features2(physical, &mut features) };
    fault.device_fault.get()
}

/// Tells once why a device was lost, as far as the driver knows.
#[derive(Debug)]
pub(crate) struct FaultReport {
    is_offered: bool,
    gpu: String,
    reported: AtomicBool,
}

impl FaultReport {
    pub(crate) fn new(instance: &Instance, physical: vk::PhysicalDevice, is_offered: bool) -> Self {
        Self {
            is_offered,
            gpu: gpu_name(instance, physical),
            reported: AtomicBool::new(false),
        }
    }

    pub(crate) fn observe(&self, device: &Device, result: vk::Result) {
        if result != vk::Result::ERROR_DEVICE_LOST || self.reported.swap(true, Ordering::AcqRel) {
            return;
        }
        let gpu = &self.gpu;
        if !self.is_offered {
            tracing::error!(%gpu, "GPU device lost; the driver offers no fault report");
            return;
        }
        let within = COLLECTED_WITHIN.as_nanos() as u64;
        match unsafe { device.get_device_fault_reports(within) } {
            Ok(faults) => {
                let faults: Vec<_> = faults.iter().map(describe).collect();
                tracing::error!(%gpu, "GPU device lost: {}", faults.join("; "));
            }
            Err(error) => {
                tracing::error!(%gpu, "GPU device lost; failed to read the fault report: {error}")
            }
        }
    }
}

fn gpu_name(instance: &Instance, physical: vk::PhysicalDevice) -> String {
    let mut driver = vk::PhysicalDeviceVulkan12Properties::default();
    let mut properties = vk::PhysicalDeviceProperties2::default().push_next(&mut driver);
    unsafe { instance.get_physical_device_properties2(physical, &mut properties) };
    format!(
        "{} ({} {})",
        properties.properties.device_name().to_string_lossy(),
        driver.driver_name().to_string_lossy(),
        driver.driver_info().to_string_lossy()
    )
}

fn describe(fault: &vk::DeviceFaultInfoKHR<'_>) -> String {
    let mut parts = vec![format!(
        "{} ({:?})",
        fault.description().to_string_lossy(),
        fault.flags
    )];
    for (what, address) in [
        ("memory", &fault.fault_address_info),
        ("instruction", &fault.instruction_address_info),
    ] {
        if address.address_type != vk::DeviceFaultAddressTypeKHR::NONE {
            parts.push(format!(
                "{what} {:?} at {:#x} (±{:#x})",
                address.address_type, address.reported_address, address.address_precision
            ));
        }
    }
    let vendor = &fault.vendor_info;
    if !vendor.description().is_empty() {
        parts.push(format!(
            "{} (code {:#x}, data {:#x})",
            vendor.description().to_string_lossy(),
            vendor.vendor_fault_code,
            vendor.vendor_fault_data
        ));
    }
    parts.join(", ")
}

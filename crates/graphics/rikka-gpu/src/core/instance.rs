use std::ffi::{CStr, CString, c_char, c_void};

use rikka_vulkan::{Entry, Instance, vk};
use vk::Extension;

#[cfg(unix)]
use crate::core::direct_drivers::DirectDrivers;
use crate::error::{Error, Result};

const VALIDATION_LAYER: &CStr = c"VK_LAYER_KHRONOS_validation";

const VALIDATION_CHECKS: [&CStr; 4] = [
    c"validate_sync",
    c"validate_best_practices",
    c"validate_best_practices_amd",
    c"validate_best_practices_nvidia",
];

static ENABLED: vk::Bool32 = vk::TRUE;

fn validation_settings() -> Vec<vk::LayerSettingEXT<'static>> {
    VALIDATION_CHECKS
        .iter()
        .map(|check| {
            let mut setting = vk::LayerSettingEXT::default()
                .layer_name(VALIDATION_LAYER)
                .setting_name(check)
                .ty(vk::LayerSettingTypeEXT::BOOL32);
            setting.value_count = 1;
            setting.p_values = std::ptr::from_ref(&ENABLED).cast();
            setting
        })
        .collect()
}

pub struct VulkanInstance {
    app_name: String,
    entry: Entry,
    instance: Instance,
    messenger: Option<vk::DebugUtilsMessengerEXT>,
    extensions: vk::ExtensionSet,
    #[cfg(unix)]
    _drivers: Option<DirectDrivers>,
}

impl VulkanInstance {
    pub fn new(app_name: &str, validation: bool) -> Result<Self> {
        let entry = unsafe { Entry::load()? };

        let version = unsafe { entry.enumerate_instance_version()? };
        if version < vk::API_VERSION_1_4 {
            let (major, minor) = vk::version_parts(version);
            return Err(Error::Unsupported(format!(
                "the Vulkan loader has version {major}.{minor}, not 1.4"
            )));
        }

        let validation_enabled = validation && Self::validation_layer_available(&entry)?;
        if validation && !validation_enabled {
            tracing::warn!("VK_LAYER_KHRONOS_validation requested but not installed");
        }
        let layer_settings = validation_enabled && Self::layer_settings_available(&entry)?;
        if validation_enabled && !layer_settings {
            tracing::warn!(
                "validation layer lacks VK_EXT_layer_settings; synchronization and \
                 best-practices validation disabled"
            );
        }

        #[cfg(unix)]
        let drivers = DirectDrivers::load()?;
        #[cfg(unix)]
        let direct = drivers.is_some();
        #[cfg(windows)]
        let direct = false;

        let offered = match direct {
            true => vk::ExtensionSet::from_iter([
                Extension::ExtDebugUtils,
                Extension::LunargDirectDriverLoading,
            ]),
            false => unsafe { entry.enumerate_instance_extension_properties(None)? }
                .as_slice()
                .into(),
        };
        let mut extensions = vk::ExtensionSet::new();
        let has_messages = offered.contains(Extension::ExtDebugUtils);
        if has_messages {
            extensions.insert(Extension::ExtDebugUtils);
        }
        if layer_settings {
            extensions.insert(Extension::ExtLayerSettings);
        }
        #[cfg(windows)]
        if offered.contains_all(&crate::win32::SURFACE_EXTENSIONS) {
            extensions.extend(crate::win32::SURFACE_EXTENSIONS);
        }
        if direct {
            extensions.insert(Extension::LunargDirectDriverLoading);
        }
        let names = extensions.names();

        let mut layers: Vec<*const c_char> = Vec::new();
        if validation_enabled {
            layers.push(VALIDATION_LAYER.as_ptr());
        }

        let settings = validation_settings();
        let mut settings_info = vk::LayerSettingsCreateInfoEXT::default().settings(&settings);
        let application = CString::new(app_name).unwrap_or_else(|_| c"rikka".to_owned());
        let app_info = vk::ApplicationInfo::default()
            .application_name(&application)
            .engine_name(c"rikka-renderer")
            .api_version(vk::API_VERSION_1_4);
        let mut create_info = vk::InstanceCreateInfo::default()
            .application_info(&app_info)
            .enabled_layer_names(&layers)
            .enabled_extension_names(&names);
        if layer_settings {
            create_info = create_info.push_next(&mut settings_info);
        }
        #[cfg(unix)]
        let mut driver_list = drivers.as_ref().map(|drivers| {
            vk::DirectDriverLoadingListLUNARG::default()
                .mode(vk::DirectDriverLoadingModeLUNARG::EXCLUSIVE)
                .drivers(drivers.infos())
        });
        #[cfg(unix)]
        if let Some(driver_list) = driver_list.as_mut() {
            create_info = create_info.push_next(driver_list);
        }

        let instance = unsafe { entry.create_instance(&create_info)? };

        let messenger = if validation_enabled && has_messages {
            match create_messenger(&instance) {
                Ok(debug) => Some(debug),
                Err(err) => {
                    tracing::warn!("failed to create debug messenger: {err}");
                    None
                }
            }
        } else {
            None
        };

        Ok(Self {
            app_name: app_name.to_owned(),
            entry,
            instance,
            messenger,
            extensions,
            #[cfg(unix)]
            _drivers: drivers,
        })
    }

    pub(crate) fn app_name(&self) -> &str {
        &self.app_name
    }

    pub(crate) fn extensions(&self) -> vk::ExtensionSet {
        self.extensions
    }

    pub(crate) fn has_extension(&self, extension: Extension) -> bool {
        self.extensions.contains(extension)
    }

    fn validation_layer_available(entry: &Entry) -> Result<bool> {
        let layers = unsafe { entry.enumerate_instance_layer_properties()? };
        Ok(layers
            .iter()
            .any(|layer| layer.layer_name() == VALIDATION_LAYER))
    }

    fn layer_settings_available(entry: &Entry) -> Result<bool> {
        let extensions =
            unsafe { entry.enumerate_instance_extension_properties(Some(VALIDATION_LAYER))? };
        let extensions = vk::ExtensionSet::from(extensions.as_slice());
        Ok(extensions.contains(Extension::ExtLayerSettings))
    }

    pub fn entry(&self) -> &Entry {
        &self.entry
    }

    pub fn handle(&self) -> &Instance {
        &self.instance
    }
}

impl Drop for VulkanInstance {
    fn drop(&mut self) {
        unsafe {
            if let Some(messenger) = self.messenger.take() {
                self.instance.destroy_debug_utils_messenger(messenger);
            }
            self.instance.destroy_instance();
        }
    }
}

fn create_messenger(instance: &Instance) -> Result<vk::DebugUtilsMessengerEXT> {
    use vk::DebugUtilsMessageSeverityFlagsEXT as Severity;
    use vk::DebugUtilsMessageTypeFlagsEXT as Kind;
    let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
        .message_severity(Severity::ERROR | Severity::WARNING)
        .message_type(Kind::VALIDATION | Kind::PERFORMANCE | Kind::GENERAL)
        .pfn_user_callback(Some(debug_callback));
    Ok(unsafe { instance.create_debug_utils_messenger(&info)? })
}

unsafe extern "system" fn debug_callback(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user_data: *mut c_void,
) -> vk::Bool32 {
    let message = unsafe { (*data).p_message };
    let message = match message.is_null() {
        true => std::borrow::Cow::Borrowed(""),
        false => unsafe { CStr::from_ptr(message) }.to_string_lossy(),
    };
    if severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR) {
        tracing::error!(target: "rikka_renderer::vulkan", "{message}");
    } else {
        tracing::warn!(target: "rikka_renderer::vulkan", "{message}");
    }
    vk::FALSE
}

impl std::fmt::Debug for VulkanInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VulkanInstance").finish_non_exhaustive()
    }
}

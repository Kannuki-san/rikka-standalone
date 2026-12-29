use rikka_vulkan::{Entry, vk};

#[test]
fn a_device_of_vulkan_1_4_answers_every_command_asked_of_it() {
    unsafe {
        let entry = Entry::load().unwrap();
        let application = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_4);
        let create_info = vk::InstanceCreateInfo::default().application_info(&application);
        let instance = entry.create_instance(&create_info).unwrap();
        let physical = instance.enumerate_physical_devices().unwrap()[0];

        let properties = {
            let mut properties = vk::PhysicalDeviceProperties2::default();
            instance.get_physical_device_properties2(physical, &mut properties);
            properties.properties
        };
        assert!(properties.api_version >= vk::API_VERSION_1_4);
        let extensions = instance.device_extensions(physical).unwrap();
        assert!(extensions.contains(vk::Extension::ExtDescriptorHeap));

        let queue = vk::DeviceQueueCreateInfo::default().queue_priorities(&[1.0]);
        let queues = [queue];
        let mut enabled = vk::ExtensionSet::new();
        enabled.insert(vk::Extension::ExtDescriptorHeap);
        let names = enabled.names();
        let mut features12 = vk::PhysicalDeviceVulkan12Features::default()
            .buffer_device_address(true)
            .timeline_semaphore(true);
        let mut features14 = vk::PhysicalDeviceVulkan14Features::default().maintenance5(true);
        let mut heap = vk::PhysicalDeviceDescriptorHeapFeaturesEXT::default().descriptor_heap(true);
        let create_info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .enabled_extension_names(&names)
            .push_next(&mut features12)
            .push_next(&mut features14)
            .push_next(&mut heap);
        let device = instance.create_device(physical, &create_info).unwrap();

        let mut timeline = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(3);
        let create_info = vk::SemaphoreCreateInfo::default().push_next(&mut timeline);
        let semaphore = device.create_semaphore(&create_info).unwrap();
        assert_eq!(device.get_semaphore_counter_value(semaphore), Ok(3));
        let signal = vk::SemaphoreSignalInfo::default()
            .semaphore(semaphore)
            .value(5);
        device.signal_semaphore(&signal).unwrap();
        let (semaphores, values) = ([semaphore], [9]);
        let wait = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        assert_eq!(device.wait_semaphores(&wait, 0), Err(vk::Result::TIMEOUT));

        device.destroy_semaphore(semaphore);
        device.destroy_device();
        instance.destroy_instance();
    }
}

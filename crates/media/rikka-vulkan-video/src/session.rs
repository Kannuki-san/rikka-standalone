use std::ptr;
use std::sync::Arc;

use rikka_vulkan::vk;

use crate::capabilities::Capabilities;
use crate::device::VideoDevice;
use crate::error::Result;
use crate::profile::Profile;
use crate::syntax::Syntax;

pub(crate) struct Session {
    device: Arc<VideoDevice>,
    pub(crate) session: vk::VideoSessionKHR,
    memory: Vec<vk::DeviceMemory>,
    pub(crate) parameters: vk::VideoSessionParametersKHR,
    pub(crate) header: Vec<u8>,
}

pub(crate) struct SessionRequest<'a> {
    pub(crate) profile: &'a Profile,
    pub(crate) capabilities: &'a Capabilities,
    pub(crate) syntax: &'a Syntax,
    pub(crate) coded: vk::Extent2D,
    pub(crate) slots: u32,
    pub(crate) quality: u32,
}

impl Session {
    pub(crate) fn new(device: &Arc<VideoDevice>, request: &SessionRequest<'_>) -> Result<Session> {
        let info = vk::VideoSessionCreateInfoKHR::default()
            .video_profile(request.profile.info())
            .queue_family_index(device.encode_family)
            .picture_format(request.capabilities.picture_format)
            .max_coded_extent(request.coded)
            .reference_picture_format(request.capabilities.reference_format)
            .max_dpb_slots(request.slots)
            .max_active_reference_pictures(1)
            .std_header_version(&request.capabilities.header_version);
        let session = unsafe { device.device.create_video_session(&info) }?;
        let mut made = Session {
            device: Arc::clone(device),
            session,
            memory: Vec::new(),
            parameters: vk::VideoSessionParametersKHR::null(),
            header: Vec::new(),
        };
        made.bind_memory()?;
        made.create_parameters(request)?;
        made.header = made.read_header(request.syntax)?;
        Ok(made)
    }

    fn bind_memory(&mut self) -> Result<()> {
        let device = Arc::clone(&self.device);
        let requirements = unsafe {
            device
                .device
                .get_video_session_memory_requirements(self.session)
        }?;
        let mut binds = Vec::with_capacity(requirements.len());
        for requirement in &requirements {
            let memory = device.allocate(
                requirement.memory_requirements,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
                vk::MemoryPropertyFlags::empty(),
            )?;
            self.memory.push(memory);
            binds.push(
                vk::BindVideoSessionMemoryInfoKHR::default()
                    .memory_bind_index(requirement.memory_bind_index)
                    .memory(memory)
                    .memory_offset(0)
                    .memory_size(requirement.memory_requirements.size),
            );
        }
        unsafe {
            device
                .device
                .bind_video_session_memory(self.session, &binds)
        }?;
        Ok(())
    }

    fn create_parameters(&mut self, request: &SessionRequest<'_>) -> Result<()> {
        let codec = request.syntax.parameters();
        let mut quality =
            vk::VideoEncodeQualityLevelInfoKHR::default().quality_level(request.quality);
        quality.p_next = codec.next();
        let mut info =
            vk::VideoSessionParametersCreateInfoKHR::default().video_session(self.session);
        info.p_next = ptr::from_ref(&quality).cast();
        self.parameters = unsafe { self.device.device.create_video_session_parameters(&info) }?;
        Ok(())
    }

    fn read_header(&self, syntax: &Syntax) -> Result<Vec<u8>> {
        let codec = syntax.header_query();
        let mut info = vk::VideoEncodeSessionParametersGetInfoKHR::default()
            .video_session_parameters(self.parameters);
        info.p_next = codec.next();
        let mut feedback = vk::VideoEncodeSessionParametersFeedbackInfoKHR::default();
        let header = unsafe {
            self.device
                .device
                .get_encoded_video_session_parameters(&info, &mut feedback)
        }?;
        if feedback.has_overrides.get() {
            tracing::debug!("the driver adjusted the parameter sets");
        }
        Ok(header)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let device = &self.device.device;
        unsafe {
            if !self.parameters.is_null() {
                device.destroy_video_session_parameters(self.parameters);
            }
            device.destroy_video_session(self.session);
            for memory in self.memory.drain(..) {
                device.free_memory(memory);
            }
        }
    }
}

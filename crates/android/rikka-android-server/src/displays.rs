use std::sync::Arc;

use rikka_android_binder::{Binder, Caller, Parcelable as _, Reader, Result, Writer};
use rikka_android_interfaces::android::gui::OverlayProperties;
use rikka_android_interfaces::android::hardware::display::IDisplayManager;
use rikka_android_types::{
    DisplayInfo, DisplayMode, DisplayShape, FrameRateCategoryRate, HdrCapabilities, Point,
};

use crate::{Device, System};

pub(crate) const DISPLAY: i32 = 0;
const NAME: &str = "Rikka";
const UNIQUE_ID: &str = "local:0";
const INTERNAL: i32 = 1;
const STATE_ON: i32 = 2;
const MODE: i32 = 1;
const SUPPORTS_PROTECTED: i32 = 1 | 1 << 1;
const IS_TRUSTED: i32 = 1 << 7;
const NANOSECONDS: f32 = 1e9;
const DISPLAY_P3: i32 = 7;

impl Device {
    pub(crate) fn display_info(&self) -> DisplayInfo {
        let (width, height, rate) = (self.width, self.height, self.refresh_rate);
        let (shorter, longer) = (width.min(height), width.max(height));
        let density = self.density as f32;
        DisplayInfo {
            flags: SUPPORTS_PROTECTED | IS_TRUSTED,
            kind: INTERNAL,
            identity: DISPLAY,
            name: Some(NAME.to_owned()),
            app_width: width,
            app_height: height,
            smallest_app_width: shorter,
            smallest_app_height: shorter,
            largest_app_width: longer,
            largest_app_height: longer,
            logical_width: width,
            logical_height: height,
            mode: MODE,
            render_frame_rate: rate,
            frame_rate_category: Some(FrameRateCategoryRate {
                normal: rate.min(60.0),
                high: rate,
            }),
            supported_refresh_rates: vec![rate],
            frame_rate_velocities: Some(Vec::new()),
            default_mode: MODE,
            user_mode: -1,
            modes: vec![DisplayMode {
                identity: MODE,
                parent: -1,
                composer_mode: -1,
                width,
                height,
                peak_refresh_rate: rate,
                vsync_rate: rate,
                alternative_refresh_rates: Some(Vec::new()),
                hdr_types: Some(Vec::new()),
                ..DisplayMode::default()
            }],
            color_modes: vec![0],
            hdr: Some(HdrCapabilities {
                max_luminance: 500.0,
                max_average_luminance: 500.0,
                ..HdrCapabilities::default()
            }),
            density: self.density,
            physical_x_dpi: density,
            physical_y_dpi: density,
            presentation_deadline: (NANOSECONDS / rate) as i64,
            state: STATE_ON,
            committed_state: STATE_ON,
            unique_id: Some(UNIQUE_ID.to_owned()),
            brightness_maximum: 1.0,
            brightness_default: 0.5,
            brightness_dim: 0.05,
            shape: Some(DisplayShape {
                unique_id: Some(UNIQUE_ID.to_owned()),
                physical_width: width,
                physical_height: height,
                specification: Some(format!("M0,0 L{width},0 L{width},{height} L0,{height} Z")),
                ratio: 1.0,
                width,
                height,
                scale: 1.0,
                ..DisplayShape::default()
            }),
            hdr_sdr_ratio: 1.0,
            ..DisplayInfo::default()
        }
    }
}

pub(crate) struct DisplayManager(pub(crate) Arc<System>);

impl IDisplayManager for DisplayManager {
    fn get_display_info(&self, _: Caller, display: i32) -> Result<Option<DisplayInfo>> {
        Ok((display == DISPLAY).then(|| self.0.device.lock().display_info()))
    }

    fn get_display_ids(&self, _: Caller, _: bool) -> Result<Vec<i32>> {
        Ok(vec![DISPLAY])
    }

    fn get_stable_display_size(&self, _: Caller) -> Result<Option<Point>> {
        let device = self.0.device.lock();
        Ok(Some(Point {
            x: device.width,
            y: device.height,
        }))
    }

    fn is_uid_present_on_display(&self, _: Caller, _: i32, display: i32) -> Result<bool> {
        Ok(display == DISPLAY)
    }

    fn register_callback(&self, caller: Caller, callback: Option<Binder>) -> Result<()> {
        self.register_callback_with_event_mask(caller, callback, i64::MAX)
    }

    fn register_callback_with_event_mask(
        &self,
        caller: Caller,
        callback: Option<Binder>,
        _: i64,
    ) -> Result<()> {
        if let Some(callback) = callback {
            self.0
                .state
                .lock()
                .display_listeners
                .insert(caller.process, callback);
        }
        Ok(())
    }

    fn are_user_disabled_hdr_types_allowed(&self, _: Caller) -> Result<bool> {
        Ok(true)
    }

    fn get_preferred_wide_gamut_color_space_id(&self, _: Caller) -> Result<i32> {
        Ok(DISPLAY_P3)
    }

    fn get_overlay_support(&self, _: Caller, _: &mut Reader, answer: &mut Writer) -> Result<()> {
        const PRESENT: i32 = 1;
        answer.i32(PRESENT);
        answer.i32(PRESENT);
        OverlayProperties::default().write(answer);
        Ok(())
    }

    fn get_supported_hdr_output_types(&self, _: Caller) -> Result<Vec<i32>> {
        Ok(Vec::new())
    }

    fn get_refresh_rate_switching_type(&self, _: Caller) -> Result<i32> {
        Ok(0)
    }
}

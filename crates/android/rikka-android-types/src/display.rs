use crate::JavaClass;
use crate::codec::parcelables;
use crate::codecs::{Always, Bool, Float, Int, Items, List, Long, Maybe, Named, Text8};
use crate::intent::Unknown;

parcelables! {
    DisplayMode {
        identity: Int,
        parent: Int,
        composer_mode: Int,
        flags: Int,
        width: Int,
        height: Int,
        peak_refresh_rate: Float,
        vsync_rate: Float,
        alternative_refresh_rates: List<Float>,
        hdr_types: List<Int>,
    }

    HdrCapabilities {
        types: Items<Int>,
        max_luminance: Float,
        max_average_luminance: Float,
        min_luminance: Float,
    }

    FrameRateCategoryRate {
        normal: Float,
        high: Float,
    }

    DisplayShape {
        kind: Int,
        unique_id: Text8,
        physical_width: Int,
        physical_height: Int,
        is_round: Bool,
        specification: Text8,
        ratio: Float,
        width: Int,
        height: Int,
        rotation: Int,
        offset_x: Int,
        offset_y: Int,
        scale: Float,
    }

    /// What apps learn about a display.
    DisplayInfo {
        layer_stack: Int,
        flags: Int,
        kind: Int,
        identity: Int,
        group: Int,
        address: Named<Unknown>,
        product: Named<Unknown>,
        name: Text8,
        app_width: Int,
        app_height: Int,
        smallest_app_width: Int,
        smallest_app_height: Int,
        largest_app_width: Int,
        largest_app_height: Int,
        logical_width: Int,
        logical_height: Int,
        /// The number of cutouts, of which there are none.
        cutout: Int,
        rotation: Int,
        mode: Int,
        render_frame_rate: Float,
        has_adaptive_refresh: Bool,
        frame_rate_category: Named<FrameRateCategoryRate>,
        supported_refresh_rates: Items<Float>,
        frame_rate_velocities: List<Maybe<Unknown>>,
        default_mode: Int,
        user_mode: Int,
        modes: Items<Always<DisplayMode>>,
        color_mode: Int,
        color_modes: Items<Int>,
        hdr: Named<HdrCapabilities>,
        is_forced_sdr: Bool,
        supports_minimal_processing: Bool,
        density: Int,
        physical_x_dpi: Float,
        physical_y_dpi: Float,
        vsync_offset: Long,
        presentation_deadline: Long,
        state: Int,
        committed_state: Int,
        owner_user: Int,
        owner_package: Text8,
        unique_id: Text8,
        remove_mode: Int,
        refresh_rate_override: Float,
        brightness_minimum: Float,
        brightness_maximum: Float,
        brightness_default: Float,
        brightness_dim: Float,
        rounded_corners: Maybe<Unknown>,
        disabled_hdr_types: Items<Int>,
        install_orientation: Int,
        shape: Maybe<DisplayShape>,
        refresh_rate_limits: Maybe<Unknown>,
        hdr_sdr_ratio: Float,
        /// A sparse array, of which there is none.
        thermal_limits: Int,
        thermal_brightness: Text8,
        can_host_tasks: Bool,
    }
}

impl JavaClass for Unknown {
    const NAME: &str = "";
}

impl JavaClass for FrameRateCategoryRate {
    const NAME: &str = "android.view.FrameRateCategoryRate";
}

impl JavaClass for HdrCapabilities {
    const NAME: &str = "android.view.Display$HdrCapabilities";
}

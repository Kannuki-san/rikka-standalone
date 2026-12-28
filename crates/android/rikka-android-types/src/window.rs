use rikka_android_binder::{Parcelable, ParcelFile, Reader, Result, Writer};

use crate::codec::parcelables;
use crate::codecs::{
    Always, Bool, Float, Int, Items, List, Long, Maybe, Object, Styled, Text,
};
use crate::intent::Unknown;
use crate::{ActivityWindowInfo, Configuration, DisplayShape, Rect};

parcelables! {
    /// How a window wants to be laid out.
    LayoutParams {
        width: Int,
        height: Int,
        x: Int,
        y: Int,
        kind: Int,
        flags: Int,
        private_flags: Int,
        soft_input_mode: Int,
        cutout_mode: Int,
        gravity: Int,
        horizontal_margin: Float,
        vertical_margin: Float,
        format: Int,
        animations: Int,
        alpha: Float,
        dim: Float,
        dim_color: Long,
        screen_brightness: Float,
        button_brightness: Float,
        rotation_animation: Int,
        token: Object,
        context_token: Object,
        package: Text,
        title: Styled,
        screen_orientation: Int,
        refresh_rate: Float,
        display_mode: Int,
        min_refresh_rate: Float,
        max_refresh_rate: Float,
        system_ui: Int,
        subtree_system_ui: Int,
        has_system_ui_listeners: Bool,
        input_features: Int,
        user_activity_timeout: Long,
        surface_insets: Always<Rect>,
        has_manual_surface_insets: Bool,
        ignores_z_order_for_insets: Bool,
        keeps_surface_insets: Bool,
        accessibility_anchor: Long,
        accessibility_title: Styled,
        color_mode: Int,
        hide_timeout: Long,
        appearance: Int,
        behavior: Int,
        fit_insets_types: Int,
        fit_insets_sides: Int,
        fits_invisible_insets: Bool,
        prefers_minimal_processing: Bool,
        blur_behind_radius: Int,
        has_wallpaper_touch: Bool,
        provided_insets: List<Maybe<Unknown>>,
        forcibly_shown_types: Int,
        rotated: List<Maybe<Unknown>>,
        display_flags: Int,
        hdr_headroom: Float,
        boosts_frame_rate_on_touch: Bool,
        balances_frame_rate_power: Bool,
        rendering_hints: Int,
    }

    /// Where a window lies.
    ClientWindowFrames {
        frame: Always<Rect>,
        display: Always<Rect>,
        parent: Always<Rect>,
        attached: Maybe<Rect>,
        is_clipped_by_cutout: Bool,
        scale: Float,
        sequence: Int,
    }

    MergedConfiguration {
        global: Always<Configuration>,
        override_: Always<Configuration>,
        merged: Always<Configuration>,
    }

    PrivacyIndicatorBounds {
        bounds: List<Maybe<Rect>>,
        rotation: Int,
    }

    /// Something that covers a part of windows, such as a keyboard.
    InsetsSource {
        identity: Int,
        kind: Int,
        frame: Always<Rect>,
        visible_frame: Maybe<Rect>,
        is_visible: Bool,
        flags: Int,
        side: Int,
        bounds: List<Maybe<Rect>>,
        insets_bounds: List<Maybe<Rect>>,
        attached: Maybe<Unknown>,
    }

    InsetsState {
        display: Always<Rect>,
        /// The number of cutouts, of which there are none.
        cutout: Int,
        rounded_corners: Maybe<Nowhere>,
        rounded_corner_frame: Always<Rect>,
        privacy_indicators: Maybe<PrivacyIndicatorBounds>,
        shape: Maybe<DisplayShape>,
        sequence: Int,
        sources: Items<Maybe<InsetsSource>>,
    }

    /// `RoundedCorners` of a display without any.
    Nowhere {
        count: Int,
    }

    InsetsControls {
        controls: List<Maybe<Unknown>>,
        sequence: Int,
    }

    /// What the window manager answers to a wish for another layout.
    WindowLayoutResult {
        frames: Always<ClientWindowFrames>,
        configuration: Always<MergedConfiguration>,
        insets: Always<InsetsState>,
        controls: Maybe<InsetsControls>,
        sync_sequence: Int,
        activity_window: Maybe<ActivityWindowInfo>,
        uses_synced_insets: Bool,
    }

    /// A layer of the screen, as native code knows it.
    NativeSurface {
        client: Object,
        handle: Object,
        layer: Int,
        name: Text,
        transform_hint: Int,
        width: Int,
        height: Int,
        format: Int,
    }

    /// A layer of the screen, as Java knows it.
    SurfaceControl {
        width: Int,
        height: Int,
        native: Maybe<NativeSurface>,
    }
}

/// The way input reaches a window.
#[derive(Debug, Default)]
pub struct InputChannel(pub Option<OpenChannel>);

#[derive(Debug)]
pub struct OpenChannel {
    pub name: String,
    pub socket: ParcelFile,
    pub token: rikka_android_binder::Binder,
}

impl Parcelable for InputChannel {
    fn write(&self, parcel: &mut Writer) {
        parcel.optional(self.0.as_ref(), |parcel, channel| {
            parcel.sized(|parcel| {
                parcel.string(&channel.name);
                parcel.i32(1);
                channel.socket.write(parcel);
                parcel.binder(Some(&channel.token));
            });
        });
    }

    fn read(_: &mut Reader) -> Result<Self> {
        Err(rikka_android_binder::Error::Parcel)
    }
}

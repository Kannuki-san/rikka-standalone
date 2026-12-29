use std::os::fd::OwnedFd;
use std::sync::{Arc, Weak};

use rikka_android_binder::{Binder, Caller, Error, Exception, ParcelFile, Reader, Result, Writer};
use rikka_android_interfaces::android::view::{
    IWindowId, IWindowIdServer, IWindowManager, IWindowProxy, IWindowSession, IWindowSessionServer,
};
use rikka_android_types::{
    ActivityWindowInfo, Bundle, ClientWindowFrames, ClipData, DisplayInfo, InputChannel,
    InsetsControls, InsetsState, LayoutParams, MergedConfiguration, Nowhere, OpenChannel, Point,
    PrivacyIndicatorBounds, Rect, Region, SurfaceControl, WindowLayoutResult,
};
use rustix::net::{AddressFamily, SocketFlags, SocketType};

use crate::System;
use crate::activities::{Task, Token};
use crate::displays::DISPLAY;
use crate::input_way::InputWay;
use crate::system::State;

const ADDED_IN_TOUCH_MODE: i32 = 1;
const ADDED_VISIBLE: i32 = 1 << 1;
const NO_SUCH_ACTIVITY: i32 = -1;
const FIRST_TIME: i32 = 1;
const VISIBLE: i32 = 0;
pub(crate) const MATCH_PARENT: i32 = -1;
const FIRST_SUB_WINDOW: i32 = 1000;
const LAST_SUB_WINDOW: i32 = 1999;
const MEDIA_WINDOWS: [i32; 2] = [1001, 1004];
pub(crate) const BASE_WINDOW: i32 = 1;
const BEHIND_PARENT: i32 = -1;
const ABOVE_ACTIVITIES: i32 = i32::MAX;
const NO_INPUT_CHANNEL: i32 = 1 << 1;
const CHANNEL_BUFFER: usize = 32 * 1024;

const LEFT: i32 = 0x03;
const RIGHT: i32 = 0x05;
const HORIZONTAL: i32 = 0x07;
const TOP: i32 = 0x30;
const BOTTOM: i32 = 0x50;
const VERTICAL: i32 = 0x70;

#[derive(Debug)]
pub(crate) struct Window {
    pub(crate) client: IWindowProxy,
    pub(crate) process: i32,
    pub(crate) task: i32,
    pub(crate) attributes: LayoutParams,
    parent: Option<Binder>,
    pub(crate) frame: Rect,
    requested: (i32, i32),
    pub(crate) is_visible: bool,
    pub(crate) layer: i32,
    order: i32,
    pub(crate) input: Option<InputWay>,
    pub(crate) channel: Option<Binder>,
    sequence: i32,
    identity: Binder,
}

const DIMS_BEHIND: i32 = 1 << 1;

impl Window {
    fn is_inside_another(&self) -> bool {
        (FIRST_SUB_WINDOW..=LAST_SUB_WINDOW).contains(&self.attributes.kind)
    }
}

fn place(attributes: &LayoutParams, wished: (i32, i32), around: &Rect, limits: &Rect) -> Rect {
    let side = |given: i32, wished: i32, whole: i32| match given {
        MATCH_PARENT => whole,
        exact if exact > 0 => exact,
        _ if wished > 0 => wished,
        _ => whole,
    };
    let width = side(attributes.width, wished.0, around.width());
    let height = side(attributes.height, wished.1, around.height());
    let start = |gravity: i32, first: i32, last: i32, from: i32, to: i32, len: i32, offset: i32| {
        match gravity {
            _ if gravity == first => from + offset,
            _ if gravity == last => to - len - offset,
            _ => from + (to - from - len) / 2 + offset,
        }
    };
    let gravity = attributes.gravity;
    let left = start(
        gravity & HORIZONTAL,
        LEFT,
        RIGHT,
        around.left,
        around.right,
        width,
        attributes.x,
    );
    let top = start(
        gravity & VERTICAL,
        TOP,
        BOTTOM,
        around.top,
        around.bottom,
        height,
        attributes.y,
    );
    let may_leave = attributes.flags & (1 << 9) != 0;
    let (left, top) = match may_leave {
        true => (left, top),
        false => (
            left.min(limits.right - width).max(limits.left),
            top.min(limits.bottom - height).max(limits.top),
        ),
    };
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

impl System {
    fn layout(&self, state: &State, window: &Window) -> Option<WindowLayoutResult> {
        let task = state.tasks.task(window.task)?;
        let bounds = Rect::of_size(task.width, task.height);
        let configuration = self.task_configuration(task);
        let shape = self.device.lock().display_info().shape;
        Some(WindowLayoutResult {
            frames: ClientWindowFrames {
                frame: window.frame.clone(),
                display: bounds.clone(),
                parent: bounds.clone(),
                attached: window
                    .is_inside_another()
                    .then(|| self.around(state, window, task)),
                scale: 1.0,
                sequence: window.sequence,
                ..ClientWindowFrames::default()
            },
            configuration: MergedConfiguration {
                global: configuration.clone(),
                override_: configuration.clone(),
                merged: configuration,
            },
            insets: InsetsState {
                display: bounds.clone(),
                rounded_corners: Some(Nowhere::default()),
                rounded_corner_frame: bounds.clone(),
                privacy_indicators: Some(PrivacyIndicatorBounds {
                    bounds: Some(vec![None; 4]),
                    rotation: 0,
                }),
                shape,
                ..InsetsState::default()
            },
            controls: Some(InsetsControls::default()),
            sync_sequence: -1,
            activity_window: Some(ActivityWindowInfo {
                is_embedded: false,
                task_bounds: bounds.clone(),
                fragment_bounds: bounds,
            }),
            uses_synced_insets: false,
        })
    }

    fn around(&self, state: &State, window: &Window, task: &Task) -> Rect {
        let parent = window
            .parent
            .as_ref()
            .and_then(|parent| state.windows.iter().find(|other| other.client.0 == *parent));
        match parent {
            Some(parent) => parent.frame.clone(),
            None => Rect::of_size(task.width, task.height),
        }
    }

    fn move_window(&self, state: &mut State, at: usize) {
        let window = &state.windows[at];
        let Some(task) = state.tasks.task(window.task) else {
            return;
        };
        let around = self.around(state, window, task);
        let limits = Rect::of_size(task.width, task.height);
        let frame = place(&window.attributes, window.requested, &around, &limits);
        let insets = &window.attributes.surface_insets;
        let layer = window.layer;
        let corner = (frame.left - insets.left, frame.top - insets.top);
        state
            .surfaces
            .place(layer, corner.0 as f32, corner.1 as f32);
        let attributes = &state.windows[at].attributes;
        let dim = match attributes.flags & DIMS_BEHIND {
            0 => 0.0,
            _ => attributes.dim.clamp(0.0, 1.0),
        };
        state.surfaces.dim_behind(layer, dim);
        state.windows[at].frame = frame;
    }

    pub(crate) fn resize_windows(&self, state: &mut State, task: i32) {
        for at in 0..state.windows.len() {
            if state.windows[at].task != task {
                continue;
            }
            state.windows[at].sequence += 1;
            self.move_window(state, at);
            let window = &state.windows[at];
            let layout = self.layout(state, window);
            let told = window
                .client
                .resized(&layout, &false, &true, &DISPLAY, &false, &false);
            if let Err(error) = told {
                tracing::debug!(%error, "app hears no more of its window");
            }
        }
    }

    fn remove_window(&self, state: &mut State, client: &Binder) {
        let gone: Vec<_> = state
            .windows
            .iter()
            .filter(|window| window.client.0 == *client || window.parent.as_ref() == Some(client))
            .map(|window| window.layer)
            .collect();
        for layer in gone {
            state.surfaces.remove(layer);
        }
        state
            .windows
            .retain(|window| window.client.0 != *client && window.parent.as_ref() != Some(client));
        self.follow_focus(state);
        self.show(state);
    }
}

pub(crate) struct WindowSession(pub(crate) Arc<System>);

impl WindowSession {
    fn adopt(&self, client: Option<&Binder>, surface: Option<SurfaceControl>) {
        let Some(handle) = surface.and_then(|surface| surface.native?.handle) else {
            return;
        };
        let mut state = self.0.state.lock();
        let window = state
            .windows
            .iter()
            .find(|window| Some(&window.client.0) == client);
        if let Some(layer) = window.map(|window| window.layer) {
            state.surfaces.put_into(&handle, layer);
        }
    }

    fn relayout(
        &self,
        client: Option<Binder>,
        attributes: Option<LayoutParams>,
        requested: (i32, i32),
        visibility: i32,
        sequence: i32,
    ) -> Result<(i32, Option<WindowLayoutResult>, Option<SurfaceControl>)> {
        let mut state = self.0.state.lock();
        let at = state
            .windows
            .iter()
            .position(|window| Some(&window.client.0) == client.as_ref());
        let Some(at) = at else {
            return Ok((0, None, None));
        };
        let window = &mut state.windows[at];
        if let Some(attributes) = attributes {
            window.attributes = attributes;
        }
        window.requested = requested;
        window.sequence = sequence.max(window.sequence);
        let was_visible = window.is_visible;
        window.is_visible = visibility == VISIBLE;
        let is_shown = window.is_visible;
        let layer = window.layer;
        self.0.move_window(&mut state, at);
        state.surfaces.show(layer, is_shown);
        self.0.follow_focus(&mut state);
        self.0.show(&mut state);
        let window = &state.windows[at];
        let insets = &window.attributes.surface_insets;
        let (width, height) = (
            window.frame.width() + insets.left + insets.right,
            window.frame.height() + insets.top + insets.bottom,
        );
        let surface = is_shown
            .then(|| state.surfaces.control(layer, width, height))
            .flatten();
        let result = self.0.layout(&state, window);
        let flags = if is_shown && !was_visible {
            FIRST_TIME
        } else {
            0
        };
        Ok((flags, result, Some(surface.unwrap_or_default())))
    }
}

fn input_channel(name: &str) -> Result<(OwnedFd, InputChannel)> {
    let (own, theirs) = rustix::net::socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )
    .map_err(std::io::Error::from)?;
    for socket in [&own, &theirs] {
        rustix::net::sockopt::set_socket_send_buffer_size(socket, CHANNEL_BUFFER)
            .map_err(std::io::Error::from)?;
        rustix::net::sockopt::set_socket_recv_buffer_size(socket, CHANNEL_BUFFER)
            .map_err(std::io::Error::from)?;
    }
    let channel = InputChannel(Some(OpenChannel {
        name: name.to_owned(),
        socket: ParcelFile(theirs),
        token: Binder::new(Token("android.os.InputChannel")),
    }));
    Ok((own, channel))
}

impl IWindowSession for WindowSession {
    fn add_to_display(
        &self,
        caller: Caller,
        client: Option<Binder>,
        attributes: Option<LayoutParams>,
        visibility: i32,
        display: i32,
        types: i32,
    ) -> Result<(i32, Option<InputChannel>, Option<WindowLayoutResult>)> {
        self.add_to_display_as_user(caller, client, attributes, visibility, display, 0, types)
    }

    fn add_to_display_as_user(
        &self,
        caller: Caller,
        client: Option<Binder>,
        attributes: Option<LayoutParams>,
        visibility: i32,
        _: i32,
        _: i32,
        _: i32,
    ) -> Result<(i32, Option<InputChannel>, Option<WindowLayoutResult>)> {
        let (Some(client), Some(attributes)) = (client, attributes) else {
            return Err(Error::Parcel);
        };
        let mut state = self.0.state.lock();
        let is_inside = (FIRST_SUB_WINDOW..=LAST_SUB_WINDOW).contains(&attributes.kind);
        let parent = attributes.token.clone().filter(|_| is_inside);
        let of_parent = parent.as_ref().and_then(|parent| {
            state
                .windows
                .iter()
                .find(|window| window.client.0 == *parent)
        });
        let of_activity = attributes
            .token
            .as_ref()
            .and_then(|token| state.tasks.activity(token));
        let own = || {
            state
                .tasks
                .activities()
                .rev()
                .find(|activity| activity.process == caller.process)
        };
        let task = of_parent
            .map(|parent| parent.task)
            .or_else(|| of_activity.map(|activity| activity.task))
            .or_else(|| own().map(|activity| activity.task));
        let Some(task) = task else {
            return Ok((NO_SUCH_ACTIVITY, None, None));
        };
        let above = of_parent.map(|parent| parent.layer);
        let order = match (of_parent, of_activity) {
            (Some(parent), _) => parent.order,
            (None, Some(activity)) => {
                activity.identity * 2 + i32::from(attributes.kind != BASE_WINDOW)
            }
            (None, None) => ABOVE_ACTIVITIES,
        };
        let height = match is_inside {
            true if MEDIA_WINDOWS.contains(&attributes.kind) => BEHIND_PARENT,
            true => attributes.kind,
            false => order,
        };
        let name = attributes
            .title
            .clone()
            .unwrap_or_else(|| "window".to_owned());
        let (input, channel) = match attributes.input_features & NO_INPUT_CHANNEL {
            0 => {
                let (input, channel) = input_channel(&name)?;
                (Some(InputWay::new(input, &self.0.answers)?), Some(channel))
            }
            _ => (None, Some(InputChannel::default())),
        };
        let layer = state.surfaces.add_window(&name, task, above, height);
        let identified = client.clone();
        let at = state
            .windows
            .partition_point(|window| window.order <= order);
        state.windows.insert(
            at,
            Window {
                order,
                client: IWindowProxy(client),
                process: caller.process,
                task,
                attributes,
                parent,
                frame: Rect::default(),
                requested: (0, 0),
                is_visible: false,
                layer,
                input,
                channel: channel
                    .as_ref()
                    .and_then(|channel| Some(channel.0.as_ref()?.token.clone())),
                sequence: 0,
                identity: Binder::new(IWindowIdServer(WindowIdentity {
                    system: Arc::downgrade(&self.0),
                    client: identified,
                })),
            },
        );
        self.0.move_window(&mut state, at);
        let result = self.0.layout(&state, &state.windows[at]);
        let _ = visibility;
        let in_touch_mode = match state.is_by_keys {
            true => 0,
            false => ADDED_IN_TOUCH_MODE,
        };
        Ok((ADDED_VISIBLE | in_touch_mode, channel, result))
    }

    fn remove(&self, _: Caller, client: Option<Binder>) -> Result<()> {
        if let Some(client) = client {
            self.0.remove_window(&mut self.0.state.lock(), &client);
        }
        Ok(())
    }

    fn relayout(
        &self,
        _: Caller,
        client: Option<Binder>,
        attributes: Option<LayoutParams>,
        width: i32,
        height: i32,
        visibility: i32,
        _: i32,
        sequence: i32,
        _: i32,
    ) -> Result<(i32, Option<WindowLayoutResult>, Option<SurfaceControl>)> {
        WindowSession::relayout(
            self,
            client,
            attributes,
            (width, height),
            visibility,
            sequence,
        )
    }

    fn relayout2(
        &self,
        _: Caller,
        client: Option<Binder>,
        attributes: Option<LayoutParams>,
        width: i32,
        height: i32,
        visibility: i32,
        _: i32,
        sequence: i32,
        _: i32,
        surface: Option<SurfaceControl>,
    ) -> Result<(i32, Option<WindowLayoutResult>)> {
        self.adopt(client.as_ref(), surface);
        let size = (width, height);
        WindowSession::relayout(self, client, attributes, size, visibility, sequence)
            .map(|(flags, layout, _)| (flags, layout))
    }

    fn relayout_async2(
        &self,
        _: Caller,
        client: Option<Binder>,
        attributes: Option<LayoutParams>,
        width: i32,
        height: i32,
        visibility: i32,
        _: i32,
        sequence: i32,
        _: i32,
        surface: Option<SurfaceControl>,
    ) -> Result<()> {
        self.adopt(client.as_ref(), surface);
        let size = (width, height);
        WindowSession::relayout(self, client, attributes, size, visibility, sequence).map(|_| ())
    }

    fn relayout_async(
        &self,
        _: Caller,
        client: Option<Binder>,
        attributes: Option<LayoutParams>,
        width: i32,
        height: i32,
        visibility: i32,
        _: i32,
        sequence: i32,
        _: i32,
    ) -> Result<()> {
        WindowSession::relayout(
            self,
            client,
            attributes,
            (width, height),
            visibility,
            sequence,
        )
        .map(|_| ())
    }

    fn out_of_memory(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(false)
    }

    fn set_insets(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
        _: Option<Rect>,
        _: Option<Rect>,
        _: Option<Region>,
    ) -> Result<()> {
        Ok(())
    }

    fn finish_drawing(&self, _: Caller, data: &mut Reader, _: &mut Writer) -> Result<()> {
        let _client = data.binder()?;
        let has_transaction = data.bool()?;
        if has_transaction {
            tracing::debug!("app hands a transaction over with its first frame");
        }
        Ok(())
    }

    fn set_wallpaper_position(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: f32,
        _: f32,
        _: f32,
        _: f32,
    ) -> Result<()> {
        Ok(())
    }

    fn on_rectangle_on_screen_requested(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Option<Rect>,
        _: i32,
    ) -> Result<()> {
        Ok(())
    }

    fn get_window_id(&self, _: Caller, client: Option<Binder>) -> Result<Option<Binder>> {
        let state = self.0.state.lock();
        let window = client.and_then(|client| state.window(&client));
        Ok(window.map(|window| window.identity.clone()))
    }

    fn poke_draw_lock(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn start_moving_task(&self, _: Caller, _: Option<Binder>, _: f32, _: f32) -> Result<bool> {
        Ok(false)
    }

    fn update_requested_visible_types(
        &self,
        _: Caller,
        _: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
        Ok(())
    }

    fn update_animating_types(&self, _: Caller, _: &mut Reader, _: &mut Writer) -> Result<()> {
        Ok(())
    }

    fn report_system_gesture_exclusion_changed(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Vec<Rect>,
    ) -> Result<()> {
        Ok(())
    }

    fn report_decor_view_gesture_interception_changed(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: bool,
    ) -> Result<()> {
        Ok(())
    }

    fn report_keep_clear_areas_changed(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Vec<Rect>,
        _: Vec<Rect>,
    ) -> Result<()> {
        Ok(())
    }

    fn set_on_back_invoked_callback_info(
        &self,
        _: Caller,
        _: &mut Reader,
        _: &mut Writer,
    ) -> Result<()> {
        Ok(())
    }

    fn clear_touchable_region(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn cancel_draw(&self, _: Caller, _: Option<Binder>, _: i32) -> Result<bool> {
        Ok(false)
    }

    fn move_focus_to_adjacent_window(&self, _: Caller, _: Option<Binder>, _: i32) -> Result<bool> {
        Ok(false)
    }

    fn drop_for_accessibility(&self, _: Caller, _: Option<Binder>, _: i32, _: i32) -> Result<bool> {
        Ok(false)
    }

    fn perform_drag(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
        _: Option<SurfaceControl>,
        _: i32,
        _: i32,
        _: i32,
        _: f32,
        _: f32,
        _: f32,
        _: f32,
        _: Option<ClipData>,
    ) -> Result<Option<Binder>> {
        Ok(None)
    }

    fn send_wallpaper_command(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Option<String>,
        _: i32,
        _: i32,
        _: i32,
        _: Option<Bundle>,
    ) -> Result<()> {
        Ok(())
    }
}

pub(crate) struct WindowManager(pub(crate) Arc<System>);

impl WindowManager {
    fn context_info(&self, answer: &mut Writer) {
        use rikka_android_binder::Parcelable as _;
        const PRESENT: i32 = 1;
        let device = self.0.device.lock();
        answer.i32(PRESENT);
        answer.i32(PRESENT);
        device
            .configuration(device.width, device.height)
            .write(answer);
        answer.i32(DISPLAY);
    }

    fn size(&self) -> Option<Point> {
        let device = self.0.device.lock();
        Some(Point {
            x: device.width,
            y: device.height,
        })
    }
}

impl IWindowManager for WindowManager {
    fn open_session(&self, _: Caller, _: Option<Binder>) -> Result<Option<Binder>> {
        let session = WindowSession(Arc::clone(&self.0));
        Ok(Some(Binder::new(IWindowSessionServer(session))))
    }

    fn get_initial_display_size(&self, _: Caller, _: i32) -> Result<Option<Point>> {
        Ok(self.size())
    }

    fn get_base_display_size(&self, _: Caller, _: i32) -> Result<Option<Point>> {
        Ok(self.size())
    }

    fn get_initial_display_density(&self, _: Caller, _: i32) -> Result<i32> {
        Ok(self.0.device.lock().density)
    }

    fn get_base_display_density(&self, _: Caller, _: i32) -> Result<i32> {
        Ok(self.0.device.lock().density)
    }

    fn is_keyguard_locked(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn is_keyguard_secure(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(false)
    }

    fn get_animation_scale(&self, _: Caller, _: i32) -> Result<f32> {
        Ok(1.0)
    }

    fn get_animation_scales(&self, _: Caller) -> Result<Vec<f32>> {
        Ok(vec![1.0; 3])
    }

    fn get_current_animator_scale(&self, _: Caller) -> Result<f32> {
        Ok(1.0)
    }

    fn is_in_touch_mode(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(!self.0.state.lock().is_by_keys)
    }

    fn set_in_touch_mode(&self, _: Caller, is_touched: bool, _: i32) -> Result<()> {
        self.0.state.lock().is_by_keys = !is_touched;
        Ok(())
    }

    fn get_default_display_rotation(&self, _: Caller) -> Result<i32> {
        Ok(0)
    }

    fn watch_rotation(&self, _: Caller, _: Option<Binder>, _: i32) -> Result<i32> {
        Ok(0)
    }

    fn remove_rotation_watcher(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn register_proposed_rotation_listener(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: Option<Binder>,
    ) -> Result<i32> {
        Ok(0)
    }

    fn is_rotation_frozen(&self, _: Caller) -> Result<bool> {
        Ok(true)
    }

    fn register_system_gesture_exclusion_listener(
        &self,
        _: Caller,
        _: Option<Binder>,
        _: i32,
    ) -> Result<()> {
        Ok(())
    }

    fn has_navigation_bar(&self, _: Caller, _: i32) -> Result<bool> {
        Ok(false)
    }

    fn get_current_ime_touch_region(&self, _: Caller) -> Result<Option<Region>> {
        Ok(Some(Region::default()))
    }

    fn is_window_trace_enabled(&self, _: Caller) -> Result<bool> {
        Ok(false)
    }

    fn get_window_insets(
        &self,
        _: Caller,
        _: i32,
        _: Option<Binder>,
    ) -> Result<Option<InsetsState>> {
        let device = self.0.device.lock();
        let bounds = Rect::of_size(device.width, device.height);
        Ok(Some(InsetsState {
            display: bounds.clone(),
            rounded_corner_frame: bounds,
            rounded_corners: Some(Nowhere::default()),
            privacy_indicators: Some(PrivacyIndicatorBounds {
                bounds: Some(vec![None; 4]),
                rotation: 0,
            }),
            shape: device.display_info().shape,
            ..InsetsState::default()
        }))
    }

    fn get_possible_display_info(&self, _: Caller, _: i32) -> Result<Vec<DisplayInfo>> {
        Ok(vec![self.0.device.lock().display_info()])
    }

    fn get_supported_display_hash_algorithms(&self, _: Caller) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn attach_window_context_to_display_area(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        self.context_info(answer);
        Ok(())
    }

    fn attach_window_context_to_window_token(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        self.context_info(answer);
        Ok(())
    }

    fn attach_window_context_to_display_content(
        &self,
        _: Caller,
        _: &mut Reader,
        answer: &mut Writer,
    ) -> Result<()> {
        self.context_info(answer);
        Ok(())
    }

    fn detach_window_context(&self, _: Caller, _: Option<Binder>) -> Result<()> {
        Ok(())
    }

    fn register_cross_window_blur_enabled_listener(
        &self,
        _: Caller,
        _: Option<Binder>,
    ) -> Result<bool> {
        Ok(false)
    }

    fn unregister_cross_window_blur_enabled_listener(
        &self,
        _: Caller,
        _: Option<Binder>,
    ) -> Result<()> {
        Ok(())
    }

    fn get_ime_display_id(&self, _: Caller) -> Result<i32> {
        Ok(DISPLAY)
    }

    fn register_screen_recording_callback(&self, _: Caller, _: Option<Binder>) -> Result<bool> {
        Ok(false)
    }

    fn sync_input_transactions(&self, _: Caller, _: bool) -> Result<()> {
        Ok(())
    }

    fn screenshot_wallpaper(&self, _: Caller, _: &mut Reader, _: &mut Writer) -> Result<()> {
        Err(Error::exception(
            Exception::Security,
            "wallpaper is not open to apps",
        ))
    }
}

struct WindowIdentity {
    system: Weak<System>,
    client: Binder,
}

impl IWindowId for WindowIdentity {
    fn is_focused(&self, _: Caller) -> Result<bool> {
        let system = self.system.upgrade();
        Ok(system.is_some_and(|system| {
            system.state.lock().focused_window.as_ref() == Some(&self.client)
        }))
    }
}

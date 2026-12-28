use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

use rikka_input::DeviceEvent;
use rikka_seat::{SeatEvent, SeatHost, Seats};
use rikka_sync::Mutex;
use rikka_syncobj::RenderNode;
use rikka_types::{CursorShape, TextTarget};
use rikka_wayland::{Display, EventLoop};
use rikka_wayland_client::wl_callback::{self, WlCallback};
use rikka_wayland_client::wl_compositor::WlCompositor;
use rikka_wayland_client::wl_keyboard::WlKeyboard;
use rikka_wayland_client::wl_output::{self, WlOutput};
use rikka_wayland_client::wl_pointer::WlPointer;
use rikka_wayland_client::wl_registry::{self, WlRegistry};
use rikka_wayland_client::wl_seat::{self, WlSeat};
use rikka_wayland_client::wl_subcompositor::WlSubcompositor;
use rikka_wayland_client::wl_surface::WlSurface;
use rikka_wayland_client::wl_touch::WlTouch;
use rikka_wayland_client::wp_alpha_modifier_v1::WpAlphaModifierV1;
use rikka_wayland_client::wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1;
use rikka_wayland_client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use rikka_wayland_client::wp_viewporter::WpViewporter;
use rikka_wayland_client::xdg_surface::{self, XdgSurface};
use rikka_wayland_client::xdg_toplevel::{self, XdgToplevel};
use rikka_wayland_client::xdg_wm_base::{self, XdgWmBase};
use rikka_wayland_client::zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1;
use rikka_wayland_client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1;
use rikka_wayland_client::zxdg_decoration_manager_v1::ZxdgDecorationManagerV1;
use rikka_wayland_client::{Proxy as _, Route};
use rikka_worker::{EventFd, EventNotifier, event_fd};

use crate::feedback::{Formats, Gathering};
use crate::seat::Seat;
use crate::window::Window;
use crate::{Allocator, Error, Event, Piece, Result};

const NEWEST_SEAT: u32 = 9;
const THREAD: &str = "rikka-android-desktop";
const NODE_FOLDER: &str = "/dev/dri";

/// What the desktop looks like as a whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub width: i32,
    pub height: i32,
    /// In thousandths of a hertz.
    pub refresh: i32,
}

pub(crate) struct ExplicitSync {
    pub(crate) manager: WpLinuxDrmSyncobjManagerV1,
    pub(crate) node: Arc<RenderNode>,
}

/// What the compositor offers.
pub(crate) struct Globals {
    pub(crate) compositor: WlCompositor,
    pub(crate) subcompositor: WlSubcompositor,
    pub(crate) shell: XdgWmBase,
    pub(crate) viewporter: WpViewporter,
    pub(crate) pixels: WpSinglePixelBufferManagerV1,
    pub(crate) dmabuf: ZwpLinuxDmabufV1,
    pub(crate) alpha: Option<WpAlphaModifierV1>,
    pub(crate) decorations: Option<ZxdgDecorationManagerV1>,
    pub(crate) explicit: Option<ExplicitSync>,
    /// Becomes readable when a buffer may be free again.
    pub(crate) woken: Arc<EventFd>,
}

enum Command {
    Open {
        window: i32,
        title: String,
        app: String,
        size: (i32, i32),
    },
    Title {
        window: i32,
        title: String,
    },
    Show {
        window: i32,
        pieces: Vec<Piece>,
    },
    Point {
        window: i32,
        shape: CursorShape,
    },
    Write {
        window: i32,
        target: Option<TextTarget>,
    },
    Close {
        window: i32,
    },
}

struct Link {
    commands: Mutex<Vec<Command>>,
    wake: EventNotifier,
}

/// The connection to the compositor, and the thread that serves it.
#[derive(Clone)]
pub struct Desktop {
    link: Arc<Link>,
    allocator: Arc<Allocator>,
    screen: Screen,
}

impl std::fmt::Debug for Desktop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Desktop")
            .field("screen", &self.screen)
            .finish_non_exhaustive()
    }
}

pub(crate) struct State {
    globals: Option<Globals>,
    pub(crate) windows: HashMap<i32, Window>,
    sizes: HashMap<i32, (i32, i32)>,
    gathering: Gathering,
    formats: Option<Formats>,
    screen: Screen,
    /// The devices of each seat as they are, by the name of the seat.
    devices: BTreeMap<u32, Seat>,
    devices_route: Route,
    /// The same devices, for what the desktop draws for them: the pointer and
    /// the input method.
    seats: Seats,
    events: Sender<Event>,
}

impl State {
    pub(crate) fn tell(&self, event: Event) {
        let _ = self.events.send(event);
    }
}

impl Desktop {
    /// Connects to the compositor of the session. What happens to windows is
    /// told over `events`.
    pub fn connect(events: Sender<Event>) -> Result<Self> {
        let (tell, told) = mpsc::channel();
        thread::Builder::new()
            .name(THREAD.to_owned())
            .spawn(move || {
                let mut service = match Service::start(events) {
                    Ok(service) => service,
                    Err(error) => {
                        let _ = tell.send(Err(error));
                        return;
                    }
                };
                let _ = tell.send(Ok(service.desktop.clone()));
                if let Err(error) = service.run() {
                    tracing::error!(?error, "lost the compositor");
                }
            })?;
        told.recv().map_err(|_| Error::Gone)?
    }

    #[must_use]
    pub fn screen(&self) -> Screen {
        self.screen
    }

    #[must_use]
    pub fn allocator(&self) -> &Arc<Allocator> {
        &self.allocator
    }

    fn command(&self, command: Command) {
        self.link.commands.lock().push(command);
        if let Err(error) = self.link.wake.notify() {
            tracing::error!(%error, "failed to wake desktop thread");
        }
    }

    /// Opens a window of a wished size in pixels.
    pub fn open(&self, window: i32, title: &str, app: &str, size: (i32, i32)) {
        self.command(Command::Open {
            window,
            title: title.to_owned(),
            app: app.to_owned(),
            size,
        });
    }

    pub fn set_title(&self, window: i32, title: &str) {
        let title = title.to_owned();
        self.command(Command::Title { window, title });
    }

    /// Shows layers in a window, from the bottom to the top, all at once. Those
    /// that are not among them go.
    pub fn show(&self, window: i32, pieces: Vec<Piece>) {
        self.command(Command::Show { window, pieces });
    }

    pub fn close(&self, window: i32) {
        self.command(Command::Close { window });
    }

    /// Gives the pointer a shape while it is over a window.
    pub fn point(&self, window: i32, shape: CursorShape) {
        self.command(Command::Point { window, shape });
    }

    /// Lets the input method write where `target` says, or nowhere.
    pub fn write(&self, window: i32, target: Option<TextTarget>) {
        self.command(Command::Write { window, target });
    }
}

/// Finds the node of the device the compositor draws with.
fn render_node(formats: &Formats) -> Result<PathBuf> {
    use std::os::unix::fs::MetadataExt as _;
    let device = formats.device.ok_or(Error::NoDevice)?;
    let nodes = std::fs::read_dir(NODE_FOLDER)?
        .flatten()
        .map(|entry| entry.path());
    let mut nodes: Vec<_> = nodes
        .filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("renderD")
        })
        .collect();
    nodes.sort();
    let same_card = |path: &PathBuf| {
        let folder = |number: u64| {
            let (major, minor) = (rustix::fs::major(number), rustix::fs::minor(number));
            std::fs::canonicalize(format!("/sys/dev/char/{major}:{minor}/device")).ok()
        };
        let own = std::fs::metadata(path)
            .ok()
            .and_then(|found| folder(found.rdev()));
        own.is_some()
            && own
                == std::fs::canonicalize(format!(
                    "/sys/dev/char/{}:{}/device",
                    device.major, device.minor
                ))
                .ok()
    };
    let found = nodes.iter().find(|path| same_card(path)).cloned();
    found
        .or_else(|| nodes.into_iter().next())
        .ok_or(Error::NoDevice)
}

fn listen(events: &mut EventLoop<State>) {
    Seats::listen(events.queue_mut());
    listen_to_windows(events);
    events.on::<WlRegistry>(|state, registry, event| match event {
        wl_registry::Event::Global {
            name,
            interface,
            version,
        } if interface == WlSeat::INTERFACE.name => {
            state.seats.add(&registry, name, version);
            let seat: WlSeat = registry
                .via(&state.devices_route)
                .bind(name, version.min(NEWEST_SEAT));
            seat.set_key(name);
            state.devices.insert(name, Seat::default());
        }
        wl_registry::Event::GlobalRemove { name } => {
            state.seats.remove(name);
            state.devices.remove(&name);
        }
        _ => {}
    });
    events.on::<XdgWmBase>(|_, shell, event| {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    });
    events.on::<WlOutput>(|state, _, event| {
        if let wl_output::Event::Mode {
            flags,
            width,
            height,
            refresh,
        } = event
            && flags.contains(wl_output::Mode::CURRENT)
        {
            state.screen = Screen {
                width,
                height,
                refresh,
            };
        }
    });
    events.on::<ZwpLinuxDmabufFeedbackV1>(|state, _, event| {
        if let Some(formats) = state.gathering.hear(event) {
            state.formats = Some(formats);
        }
    });
}

/// Hears the devices as they are, which apps want to know them as.
fn listen_to_devices(events: &mut EventLoop<State>) {
    events.on::<WlSeat>(|state, seat, event| {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            if let Some(own) = seat.key().and_then(|name| state.devices.get_mut(&name)) {
                own.fit(&seat, capabilities);
            }
        }
    });
    events.on::<WlPointer>(|state, pointer, event| {
        if let Some(seat) = pointer.key().and_then(|name| state.devices.get_mut(&name)) {
            seat.hear_pointer(event, &state.events);
        }
    });
    events.on::<WlKeyboard>(|state, keyboard, event| {
        if let Some(seat) = keyboard.key().and_then(|name| state.devices.get_mut(&name)) {
            seat.hear_keyboard(event, &state.events);
        }
    });
    events.on::<WlTouch>(|state, touch, event| {
        if let Some(seat) = touch.key().and_then(|name| state.devices.get_mut(&name)) {
            seat.hear_touch(event, &state.events);
        }
    });
}

fn listen_to_windows(events: &mut EventLoop<State>) {
    events.on::<XdgToplevel>(|state, toplevel, event| {
        let Some(window) = toplevel.key::<u32>().map(|key| key as i32) else {
            return;
        };
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                state.sizes.insert(window, (width, height));
            }
            xdg_toplevel::Event::Close => state.tell(Event::Closed { window }),
            _ => {}
        }
    });
    events.on::<XdgSurface>(|state, xdg, event| {
        let xdg_surface::Event::Configure { serial } = event else {
            return;
        };
        let Some(number) = xdg.key::<u32>().map(|key| key as i32) else {
            return;
        };
        let size = state.sizes.remove(&number);
        let (Some(globals), Some(window)) = (&state.globals, state.windows.get_mut(&number)) else {
            return;
        };
        let before = window.size;
        let is_first = !window.is_configured;
        let size = size.unwrap_or(before);
        window.configure(globals, serial, size);
        if is_first || size != before {
            state.tell(Event::Resized {
                window: number,
                width: size.0,
                height: size.1,
            });
        }
    });
    events.on::<WlCallback>(|state, callback, event| {
        if let (Some(window), wl_callback::Event::Done { .. }) = (callback.key::<u32>(), event) {
            state.tell(Event::Frame {
                window: window as i32,
            });
        }
    });
}

impl SeatHost for State {
    fn seats(&mut self) -> &mut Seats {
        &mut self.seats
    }

    fn handle_event(&mut self, event: SeatEvent) {
        let SeatEvent::Input { surface, event } = event else {
            return;
        };
        let Some(window) = window_of(&surface) else {
            return;
        };
        match event {
            DeviceEvent::Preedit { text, cursor } => {
                let cursor = cursor.map_or(text.len(), |cursor| cursor.end);
                self.tell(Event::Composing {
                    window,
                    text,
                    cursor,
                });
            }
            DeviceEvent::Commit(text) => self.tell(Event::Written { window, text }),
            _ => {}
        }
    }
}

fn window_of(surface: &WlSurface) -> Option<i32> {
    surface.key::<u32>().map(|key| key as i32)
}

impl State {
    /// Gives the pointer and the input method what the windows want of them.
    fn follow_windows(&mut self) {
        for window in self.windows.values() {
            self.seats.show_cursor(&window.surface, window.cursor, 1);
        }
        let windows = &self.windows;
        self.seats
            .follow_text_targets(|surface| windows.get(&window_of(surface)?)?.text);
    }

    fn obey(&mut self, command: Command) {
        let Some(globals) = &self.globals else {
            return;
        };
        match command {
            Command::Open {
                window,
                title,
                app,
                size,
            } => {
                let opened = Window::new(globals, window, &title, &app, size);
                self.windows.insert(window, opened);
            }
            Command::Title { window, title } => {
                if let Some(window) = self.windows.get(&window) {
                    window.toplevel.set_title(&title);
                }
            }
            Command::Show { window, pieces } => match self.windows.get_mut(&window) {
                Some(window) => window.show(globals, pieces),
                None => {
                    for piece in pieces {
                        if let crate::Contents::Buffer { released, .. } = piece.contents {
                            (released.0)();
                        }
                    }
                }
            },
            Command::Point { window, shape } => {
                if let Some(window) = self.windows.get_mut(&window) {
                    window.cursor = shape;
                }
            }
            Command::Write { window, target } => {
                if let Some(window) = self.windows.get_mut(&window) {
                    window.text = target;
                }
            }
            Command::Close { window } => {
                self.windows.remove(&window);
            }
        }
    }
}

/// What the thread of the desktop works with.
struct Service {
    events: EventLoop<State>,
    devices: EventLoop<State>,
    state: State,
    woken: Arc<EventFd>,
    desktop: Desktop,
}

impl Service {
    fn start(events: Sender<Event>) -> Result<Self> {
        let display = Display::from_env()?;
        let mut events_of = display.event_loop::<State>();
        listen(&mut events_of);
        let route = events_of.route();
        let _outputs: Vec<WlOutput> = display.bind_all(&route, 4);
        let dmabuf: ZwpLinuxDmabufV1 = display.bind_on(&route, 4..=5)?;
        dmabuf.get_default_feedback();
        let seats = Seats::builder().bind(&display, &route);
        let mut devices = display.event_loop::<State>();
        listen_to_devices(&mut devices);
        display.announce_globals(&route);
        let mut state = State {
            globals: None,
            windows: HashMap::new(),
            sizes: HashMap::new(),
            gathering: Gathering::default(),
            formats: None,
            screen: Screen {
                width: 1920,
                height: 1080,
                refresh: 60_000,
            },
            devices: BTreeMap::new(),
            devices_route: devices.route(),
            seats,
            events,
        };
        events_of.roundtrip(&mut state)?;
        events_of.roundtrip(&mut state)?;
        devices.roundtrip(&mut state)?;
        let formats = state.formats.clone().unwrap_or_default();
        let node = render_node(&formats)?;
        let allocator = Arc::new(Allocator::open(&node, formats)?);
        let (wake, woken) = event_fd()?;
        let explicit = display.bind_optional_on(&route, 1..=1).map(|manager| {
            RenderNode::open(&node).map(|node| ExplicitSync {
                manager,
                node: Arc::new(node),
            })
        });
        let woken = Arc::new(woken);
        state.globals = Some(Globals {
            compositor: display.bind_on(&route, 4..=6)?,
            subcompositor: display.bind_on(&route, 1..=1)?,
            shell: display.bind_on(&route, 1..=6)?,
            viewporter: display.bind_on(&route, 1..=1)?,
            pixels: display.bind_on(&route, 1..=1)?,
            dmabuf,
            alpha: display.bind_optional_on(&route, 1..=1),
            decorations: display.bind_optional_on(&route, 1..=1),
            explicit: explicit.transpose()?,
            woken: Arc::clone(&woken),
        });
        let screen = state.screen;
        let link = Arc::new(Link {
            commands: Mutex::default(),
            wake,
        });
        Ok(Self {
            events: events_of,
            devices,
            state,
            woken,
            desktop: Desktop {
                link,
                allocator,
                screen,
            },
        })
    }

    fn run(&mut self) -> Result<()> {
        let Self {
            events,
            devices,
            state,
            woken,
            desktop,
        } = self;
        loop {
            events.dispatch_pending(state)?;
            devices.dispatch_pending(state)?;
            let now = Instant::now();
            state
                .devices
                .values_mut()
                .for_each(|seat| seat.repeat(now, &state.events));
            Seats::repeat(state, now);
            Seats::flush(state);
            for command in std::mem::take(&mut *desktop.link.commands.lock()) {
                state.obey(command);
            }
            if let Some(globals) = &state.globals {
                let mut has_freed = false;
                for window in state.windows.values_mut() {
                    has_freed |= window.release(globals);
                }
                if has_freed {
                    state.tell(Event::Released);
                }
            }
            state.follow_windows();
            let raw = state.devices.values().filter_map(Seat::repeat_due);
            let due = raw.chain(state.seats.repeat_due()).min();
            let rest = due.map(|due| due.saturating_duration_since(Instant::now()));
            events.flush()?;
            let has_events = woken.wait_readable(events.as_fd(), rest)?;
            woken.drain();
            if has_events {
                events.blocking_dispatch(state, |_| Ok::<_, io::Error>(true))?;
            }
        }
    }
}

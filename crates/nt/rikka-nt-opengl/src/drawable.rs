use std::collections::HashMap;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::sync::Arc;

use rikka_nt_graphics::{NextPicture, Picture, screen};
use rikka_nt_kernel::subsystem::User;
use rikka_sync::Mutex;

use crate::context::current;
use crate::egl::{Display, Object, display, token};
use crate::formats::{self, Descriptor, Format};
use crate::pbuffer;

macro_rules! commands {
    ($($field:ident: $name:literal, fn($($argument:ty),*);)*) => {
        struct Commands {
            $($field: unsafe extern "C" fn($($argument),*),)*
        }

        impl Commands {
            fn load(display: &Display) -> Option<Self> {
                Some(Self {
                    $($field: unsafe {
                        std::mem::transmute::<*const (), unsafe extern "C" fn($($argument),*)>(
                            display.address_of($name)?,
                        )
                    },)*
                })
            }
        }
    };
}

commands! {
    flush: "glFlush", fn();
    finish: "glFinish", fn();
    gen_textures: "glGenTextures", fn(i32, *mut u32);
    delete_textures: "glDeleteTextures", fn(i32, *const u32);
    bind_texture: "glBindTexture", fn(u32, u32);
    fill_texture: "glEGLImageTargetTexture2DOES", fn(u32, *mut std::ffi::c_void);
    gen_framebuffers: "glGenFramebuffers", fn(i32, *mut u32);
    delete_framebuffers: "glDeleteFramebuffers", fn(i32, *const u32);
    bind_framebuffer: "glBindFramebuffer", fn(u32, u32);
    attach_texture: "glFramebufferTexture2D", fn(u32, u32, u32, u32, i32);
    allocate_texture: "glTexStorage2D", fn(u32, i32, u32, i32, i32);
    blit: "glBlitFramebuffer", fn(i32, i32, i32, i32, i32, i32, i32, i32, u32, u32);
}

const TEXTURE_2D: u32 = 0x0de1;
const READ_FRAMEBUFFER: u32 = 0x8ca8;
const DRAW_FRAMEBUFFER: u32 = 0x8ca9;
const COLOR_ATTACHMENT: u32 = 0x8ce0;
const COLOR_BUFFER_BIT: u32 = 0x4000;
const NEAREST: u32 = 0x2600;
const RGBA8: u32 = 0x8058;

#[derive(Debug)]
struct Target {
    texture: u32,
    framebuffer: u32,
    image: Object,
}

struct Presenter {
    context: Object,
    commands: Commands,
    pictures: HashMap<u64, Target>,
    resolved: Option<Target>,
    size: [u32; 2],
}

struct State {
    surface: Object,
    size: [u32; 2],
    interval: i32,
    presenter: Option<Presenter>,
}

pub(crate) struct Drawable {
    window: u64,
    pub(crate) format: &'static Format,
    state: Mutex<State>,
}

impl std::fmt::Debug for Drawable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Drawable")
            .field("window", &self.window)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

static DRAWABLES: Mutex<Option<HashMap<u64, Arc<Drawable>>>> = Mutex::new(None);

pub(crate) fn of_window(window: u64) -> Option<Arc<Drawable>> {
    DRAWABLES.lock().as_ref()?.get(&window).cloned()
}

fn size_of_window(window: u64) -> [u32; 2] {
    let size = pbuffer::size(window).or_else(|| screen().and_then(|screen| screen.size(window)));
    size.unwrap_or_default().map(|side| side.max(1))
}

impl Target {
    unsafe fn new(commands: &Commands, fill: impl FnOnce()) -> Self {
        let (mut texture, mut framebuffer) = (0, 0);
        unsafe {
            (commands.gen_textures)(1, &raw mut texture);
            (commands.bind_texture)(TEXTURE_2D, texture);
            fill();
            (commands.gen_framebuffers)(1, &raw mut framebuffer);
            (commands.bind_framebuffer)(DRAW_FRAMEBUFFER, framebuffer);
            (commands.attach_texture)(DRAW_FRAMEBUFFER, COLOR_ATTACHMENT, TEXTURE_2D, texture, 0);
        }
        Self {
            texture,
            framebuffer,
            image: Object::NONE,
        }
    }

    unsafe fn destroy(&self, display: &Display, commands: &Commands) {
        unsafe {
            (commands.delete_framebuffers)(1, &raw const self.framebuffer);
            (commands.delete_textures)(1, &raw const self.texture);
        }
        if !self.image.is_none() {
            display.destroy_image(self.image);
        }
    }
}

fn image_of(display: &Display, picture: &Picture) -> Option<Object> {
    let (offset, stride) = *picture.planes.first()?;
    let memory = picture
        .memory
        .get()
        .inspect_err(|error| tracing::warn!("failed to open picture: {error}"))
        .ok()?;
    let attributes = [
        (token::WIDTH, picture.width),
        (token::HEIGHT, picture.height),
        (token::LINUX_DRM_FOURCC, picture.format),
        (token::PLANE_FD, memory.as_raw_fd() as u32),
        (token::PLANE_OFFSET, offset),
        (token::PLANE_PITCH, stride),
        (token::PLANE_MODIFIER_LOW, picture.modifier as u32),
        (token::PLANE_MODIFIER_HIGH, (picture.modifier >> 32) as u32),
    ];
    let attributes: Vec<_> = attributes
        .into_iter()
        .flat_map(|(name, value)| [name as isize, value as isize])
        .collect();
    display
        .image(&attributes)
        .inspect_err(|error| tracing::warn!("failed to draw to picture: {error}"))
        .ok()
}

impl Presenter {
    fn new(display: &Display) -> Option<Self> {
        let commands = Commands::load(display)?;
        let context = display
            .context(token::OPENGL_API, Object::NONE, &[])
            .inspect_err(|error| tracing::warn!("no context to show pictures with: {error}"))
            .ok()?;
        Some(Self {
            context,
            commands,
            pictures: HashMap::new(),
            resolved: None,
            size: [0; 2],
        })
    }

    fn destroy(&mut self, display: &Display) {
        let targets = self.pictures.drain().map(|(_, target)| target);
        for target in targets.filter(|target| !target.image.is_none()) {
            display.destroy_image(target.image);
        }
        display.destroy_context(self.context);
    }

    unsafe fn fit(&mut self, display: &Display, size: [u32; 2]) {
        if self.size == size {
            return;
        }
        self.size = size;
        let pictures = self.pictures.drain().map(|(_, target)| target);
        for target in pictures.chain(self.resolved.take()) {
            unsafe { target.destroy(display, &self.commands) };
        }
    }

    unsafe fn copy(
        &mut self,
        display: &Display,
        picture: &Picture,
        has_samples: bool,
    ) -> Option<OwnedFd> {
        let size = [picture.width, picture.height];
        let [width, height] = size.map(|side| side as i32);
        unsafe { self.fit(display, size) };
        let commands = &self.commands;
        let framebuffer = match self.pictures.get(&picture.key) {
            Some(target) => target.framebuffer,
            None => {
                let image = image_of(display, picture)?;
                let fill = || unsafe { (commands.fill_texture)(TEXTURE_2D, image.0) };
                let mut target = unsafe { Target::new(commands, fill) };
                target.image = image;
                let framebuffer = target.framebuffer;
                self.pictures.insert(picture.key, target);
                framebuffer
            }
        };
        let copy = |from: u32, to: u32, is_flipped: bool| {
            let (first, last) = if is_flipped { (height, 0) } else { (0, height) };
            unsafe {
                (commands.bind_framebuffer)(READ_FRAMEBUFFER, from);
                (commands.bind_framebuffer)(DRAW_FRAMEBUFFER, to);
                (commands.blit)(
                    0,
                    0,
                    width,
                    height,
                    0,
                    first,
                    width,
                    last,
                    COLOR_BUFFER_BIT,
                    NEAREST,
                );
            }
        };
        if has_samples {
            let allocate =
                || unsafe { (commands.allocate_texture)(TEXTURE_2D, 1, RGBA8, width, height) };
            let resolved = self
                .resolved
                .get_or_insert_with(|| unsafe { Target::new(commands, allocate) });
            copy(0, resolved.framebuffer, false);
            copy(resolved.framebuffer, framebuffer, true);
        } else {
            copy(0, framebuffer, true);
        }
        let flush = commands.flush;
        display
            .fence(|| unsafe { flush() })
            .inspect_err(|_| unsafe { (commands.finish)() })
            .ok()
    }
}

impl Drawable {
    fn new(window: u64, format: &'static Format) -> Option<Self> {
        let size = size_of_window(window);
        let surface = display()?
            .surface(format.configuration, size)
            .inspect_err(|error| tracing::warn!("no pixels for window: {error}"))
            .ok()?;
        Some(Self {
            window,
            format,
            state: Mutex::new(State {
                surface,
                size,
                interval: 1,
                presenter: None,
            }),
        })
    }

    pub(crate) fn surface(&self) -> Object {
        self.state.lock().surface
    }

    pub(crate) fn interval(&self) -> i32 {
        self.state.lock().interval
    }

    pub(crate) fn set_interval(&self, interval: i32) {
        self.state.lock().interval = interval;
    }

    pub(crate) fn follow_window(&self) -> bool {
        let size = size_of_window(self.window);
        let mut state = self.state.lock();
        if state.size == size {
            return false;
        }
        let Some(display) = display() else {
            return false;
        };
        match display.surface(self.format.configuration, size) {
            Ok(fresh) => {
                let old = std::mem::replace(&mut state.surface, fresh);
                state.size = size;
                display.destroy_surface(old);
                true
            }
            Err(error) => {
                tracing::warn!("no pixels for window: {error}");
                false
            }
        }
    }

    fn show(&self) -> bool {
        let Some(display) = display() else {
            return false;
        };
        let mut state = self.state.lock();
        let State {
            surface,
            size,
            interval,
            presenter,
        } = &mut *state;
        if presenter.is_none() {
            *presenter = Presenter::new(display);
        }
        let Some(presenter) = presenter else {
            return false;
        };
        let Some(next) = NextPicture::take(self.window, *size) else {
            return false;
        };
        let context = presenter.context;
        let is_current = display.make_current(token::OPENGL_API, *surface, *surface, context);
        if let Err(error) = is_current {
            tracing::warn!("failed to show window: {error}");
            return false;
        }
        let has_samples = self.format.samples > 1;
        let finished = unsafe { presenter.copy(display, &next.picture, has_samples) };
        let waits = *interval > 0;
        drop(state);
        next.show(finished.as_ref(), waits);
        true
    }
}

impl Drop for Drawable {
    fn drop(&mut self) {
        let Some(display) = display() else {
            return;
        };
        let state = self.state.get_mut();
        if let Some(presenter) = &mut state.presenter {
            presenter.destroy(display);
        }
        display.destroy_surface(state.surface);
    }
}

pub(crate) fn forget(window: u64) {
    let forgotten = DRAWABLES
        .lock()
        .as_mut()
        .and_then(|drawables| drawables.remove(&window));
    drop(forgotten);
}

pub(crate) fn describe_format(_dc: u64, number: i32, len: u32, to: User<Descriptor>) -> i32 {
    let count = formats::all().len() as i32;
    let Some(to) = to.given() else {
        return count;
    };
    let Some(format) = formats::get(number) else {
        return 0;
    };
    if (len as usize) < Descriptor::LEN || to.write(Descriptor::from(format)).is_err() {
        return 0;
    }
    count
}

pub(crate) fn set_format(dc: u64, number: i32) -> bool {
    let window = screen().and_then(|screen| screen.window_of(dc));
    let (Some(window), Some(format)) = (window, formats::get(number)) else {
        return false;
    };
    let mut drawables = DRAWABLES.lock();
    let drawables = drawables.get_or_insert_default();
    let is_same = drawables
        .get(&window)
        .is_some_and(|known| std::ptr::eq(known.format, format));
    if is_same {
        return true;
    }
    let Some(drawable) = Drawable::new(window, format) else {
        return false;
    };
    drawables.retain(|window, _| screen().is_some_and(|screen| screen.size(*window).is_some()));
    drawables.insert(window, Arc::new(drawable));
    true
}

fn show(drawable: &Drawable) -> bool {
    if pbuffer::size(drawable.window).is_some() {
        return true;
    }
    let current = current();
    let is_shown = drawable.show();
    drawable.follow_window();
    match current {
        Some(current) => current.apply(),
        None => display().is_some_and(|display| {
            display
                .make_current(token::OPENGL_API, Object::NONE, Object::NONE, Object::NONE)
                .is_ok()
        }),
    };
    is_shown
}

pub(crate) fn swap(dc: u64) -> bool {
    let window = screen().and_then(|screen| screen.window_of(dc));
    window
        .and_then(of_window)
        .is_some_and(|drawable| show(&drawable))
}

pub(crate) fn swap_layer(dc: u64, planes: u32) -> bool {
    const MAIN: u32 = 1;
    planes & MAIN == 0 || swap(dc)
}

pub(crate) fn present(dc: u64, _data: u64) -> bool {
    swap(dc)
}

fn command(name: &str) {
    if let Some(address) = display().and_then(|display| display.address_of(name)) {
        let command: unsafe extern "C" fn() = unsafe { std::mem::transmute(address) };
        unsafe { command() };
    }
}

fn show_single() {
    if let Some(current) = current()
        && !current.draw.format.is_double
    {
        show(&current.draw);
    }
}

pub(crate) fn flush() {
    command("glFlush");
    show_single();
}

pub(crate) fn finish() {
    command("glFinish");
    show_single();
}

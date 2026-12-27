mod files;
mod standard;

use std::collections::HashMap;
use std::sync::Arc;

use rikka_nt_abi::Plain;
use rikka_nt_kernel::subsystem::{User, process_id};
use rikka_nt_shared::Mutex;

use self::files::{Animation, Picture};
use crate::display::Pointer;
use crate::gdi::{Format, GdiObject, Surface, insert_surface};
use crate::geometry::{Point, Rect};
use crate::handles::HandleKind;
use crate::session::Session;
use crate::text::NameOrAtom;

const STANDARD_ARROW: u16 = 32512;
const IS_ANIMATED: u32 = 0x0008;
const CURSOR_KIND: u16 = 1;

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct CursorData {
    name: u64,
    module: u64,
    kind: u16,
    bits: u16,
    padding: u32,
    flags: u32,
    hotspot: [i16; 2],
    mask: u64,
    color: u64,
    alpha: u64,
    bounds: Rect,
    user_alpha: u64,
    depth: u32,
    width: u32,
    height: u32,
    frame_count: u32,
    step_count: u32,
    unused: u32,
    frames: u64,
    sequence: u64,
    rates: u64,
    step: u32,
    end: u32,
}

unsafe impl Plain for CursorData {}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Wanted {
    pub(crate) module: u64,
    pub(crate) kind: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bits: u32,
}

unsafe impl Plain for Wanted {}

#[derive(Clone, Debug)]
pub(crate) struct Cursor {
    pub(crate) is_icon: bool,
    process: u32,
    pub(crate) hotspot: Point,
    pub(crate) mask: u32,
    pub(crate) color: u32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) module: String,
    pub(crate) name: Option<NameOrAtom>,
    pub(crate) frames: Vec<u32>,
    pub(crate) steps: Vec<(u32, u32)>,
    is_shared: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pointed {
    process: u32,
    surface: u32,
}

#[derive(Debug)]
struct State {
    all: HashMap<u32, Cursor>,
    standard: HashMap<standard::Picture, u32>,
    choices: HashMap<u32, Choice>,
    pointed: Option<Pointed>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Choice {
    selected: u32,
    show_count: i32,
}

impl State {
    fn choice(&self) -> Choice {
        self.choices.get(&process_id()).copied().unwrap_or_default()
    }

    fn choice_mut(&mut self) -> &mut Choice {
        self.choices.entry(process_id()).or_default()
    }
}

#[derive(Debug)]
pub(crate) struct Cursors(Mutex<State>);

impl Cursors {
    pub(crate) fn new() -> Self {
        Self(Mutex::new(State {
            all: HashMap::new(),
            standard: HashMap::new(),
            choices: HashMap::new(),
            pointed: None,
        }))
    }

    pub(crate) fn create(&self, session: &Session, is_icon: bool) -> u32 {
        let handle =
            session
                .windows
                .lock()
                .handles
                .insert(&session.shared, HandleKind::Cursor, 0, 0, 0);
        let handle = handle.unwrap_or_default();
        let cursor = Cursor {
            is_icon,
            process: process_id(),
            hotspot: Point::default(),
            mask: 0,
            color: 0,
            width: 0,
            height: 0,
            module: String::new(),
            name: None,
            frames: Vec::new(),
            steps: Vec::new(),
            is_shared: false,
        };
        self.0.lock().all.insert(handle, cursor);
        handle
    }

    pub(crate) fn get(&self, handle: u32) -> Option<Cursor> {
        self.0.lock().all.get(&handle).cloned()
    }

    pub(crate) fn at_step(&self, handle: u32, step: u32) -> Option<Cursor> {
        let cursor = self.get(handle)?;
        if cursor.steps.is_empty() {
            return Some(cursor);
        }
        let (frame, _) = cursor.steps[step as usize % cursor.steps.len()];
        self.get(*cursor.frames.get(frame as usize)?)
    }

    pub(crate) fn fill(
        &self,
        handle: u32,
        module: String,
        name: Option<NameOrAtom>,
        data: &CursorData,
    ) -> bool {
        const SHARED: u32 = 0x0010 | 0x0020;
        let mut state = self.0.lock();
        let Some(cursor) = state.all.get_mut(&handle) else {
            return false;
        };
        cursor.is_icon = data.kind != CURSOR_KIND;
        cursor.module = module;
        cursor.name = name;
        cursor.is_shared = data.flags & SHARED != 0;
        if data.flags & IS_ANIMATED != 0 {
            let (frames, sequence, rates) = (
                User::<u64>::new(data.frames),
                User::<u32>::new(data.sequence),
                User::<u32>::new(data.rates),
            );
            cursor.frames = (0..data.frame_count as usize)
                .filter_map(|index| frames.at(index).read().ok())
                .map(|handle| handle as u32)
                .collect();
            cursor.steps = (0..data.step_count as usize)
                .filter_map(|index| {
                    let frame = sequence.at(index).read().unwrap_or(index as u32);
                    Some((frame, rates.at(index).read().ok()?))
                })
                .collect();
            let first = cursor.frames.first().copied().unwrap_or_default();
            if let Some(first) = state.all.get(&first).cloned()
                && let Some(cursor) = state.all.get_mut(&handle)
            {
                cursor.width = first.width;
                cursor.height = first.height;
                cursor.hotspot = first.hotspot;
                cursor.mask = first.mask;
                cursor.color = first.color;
            }
            return true;
        }
        cursor.hotspot = Point {
            x: data.hotspot[0].into(),
            y: data.hotspot[1].into(),
        };
        cursor.mask = data.mask as u32;
        cursor.color = data.color as u32;
        cursor.width = data.width as i32;
        cursor.height = data.height as i32 / 2;
        true
    }

    pub(crate) fn find(
        &self,
        session: &Session,
        module: &str,
        name: &NameOrAtom,
        wanted: &Wanted,
    ) -> u32 {
        let is_icon = wanted.kind != u32::from(CURSOR_KIND);
        if standard::is_standard_module(module)
            && let Some(picture) = standard::Picture::of(name, is_icon.then_some(wanted.width))
        {
            return self.standard(session, picture);
        }
        let state = self.0.lock();
        state
            .all
            .iter()
            .find(|(_, cursor)| {
                cursor.is_shared
                    && cursor.is_icon == is_icon
                    && cursor.name.as_ref() == Some(name)
                    && cursor.module.eq_ignore_ascii_case(module)
                    && (wanted.width == 0 || wanted.width == cursor.width as u32)
                    && (wanted.height == 0 || wanted.height == cursor.height as u32)
            })
            .map_or(0, |(handle, _)| *handle)
    }

    pub(crate) fn forget_process(&self, process: u32) {
        let mut state = self.0.lock();
        state.choices.remove(&process);
        state.pointed.take_if(|pointed| pointed.process == process);
        state.all.retain(|_, cursor| cursor.process != process);
    }

    pub(crate) fn destroy(&self, session: &Session, handle: u32) -> bool {
        let cursor = {
            let mut state = self.0.lock();
            match state.all.get(&handle) {
                Some(cursor) if cursor.is_shared => return true,
                Some(_) => state.all.remove(&handle),
                None => None,
            }
        };
        let Some(cursor) = cursor else {
            return false;
        };
        for bitmap in [cursor.mask, cursor.color] {
            if bitmap != 0 {
                session.gdi.remove(bitmap);
            }
        }
        for frame in cursor.frames {
            self.destroy(session, frame);
        }
        session
            .windows
            .lock()
            .handles
            .remove(&session.shared, handle);
        true
    }

    fn standard(&self, session: &Session, picture: standard::Picture) -> u32 {
        if let Some(handle) = self.0.lock().standard.get(&picture) {
            return *handle;
        }
        let name = NameOrAtom::Atom(picture.number());
        let handle = picture
            .load()
            .map_or(0, |animation| self.enter(session, &animation, name));
        if handle == 0 {
            tracing::warn!(?picture, "no standard pointer or icon");
        }
        let mut state = self.0.lock();
        if let Some(cursor) = state.all.get_mut(&handle) {
            cursor.is_icon = matches!(picture, standard::Picture::Icon(..));
        }
        *state.standard.entry(picture).or_insert(handle)
    }

    pub(crate) fn replace_standard(&self, session: &Session, number: u16, handle: u32) -> bool {
        let name = NameOrAtom::Atom(number);
        let Some(picture) = standard::Picture::of(&name, None) else {
            return false;
        };
        let known = self.standard(session, picture);
        if known == handle {
            return true;
        }
        let Some(looks) = self.give_to_all(session, handle) else {
            return false;
        };
        self.look_like(known, looks);
        self.present(session);
        true
    }

    fn give_to_all(&self, session: &Session, handle: u32) -> Option<Cursor> {
        let mut looks = {
            let mut state = self.0.lock();
            match state.all.get(&handle)? {
                known if known.is_shared => return Some(known.clone()),
                _ => state.all.remove(&handle)?,
            }
        };
        let share = |bitmap: &mut u32| {
            if *bitmap != 0 {
                *bitmap = session.gdi.set_stock(*bitmap, true);
            }
        };
        share(&mut looks.mask);
        share(&mut looks.color);
        for frame in &looks.frames {
            if let Some(cursor) = self.0.lock().all.get_mut(frame) {
                share(&mut cursor.mask);
                share(&mut cursor.color);
                cursor.process = 0;
                cursor.is_shared = true;
            }
        }
        let mut windows = session.windows.lock();
        windows.handles.remove(&session.shared, handle);
        Some(looks)
    }

    fn look_like(&self, handle: u32, looks: Cursor) {
        let mut state = self.0.lock();
        if let Some(cursor) = state.all.get_mut(&handle) {
            *cursor = Cursor {
                name: cursor.name.clone(),
                module: cursor.module.clone(),
                is_shared: cursor.is_shared,
                process: cursor.process,
                ..looks
            };
        }
    }

    pub(crate) fn reload_standard(&self, session: &Session) {
        let known: Vec<(standard::Picture, u32)> = {
            let state = self.0.lock();
            let standard = state.standard.iter();
            standard
                .map(|(picture, handle)| (*picture, *handle))
                .collect()
        };
        for (picture, handle) in known {
            let is_pointer = matches!(picture, standard::Picture::Pointer(_));
            let Some(animation) = is_pointer.then(|| picture.load()).flatten() else {
                continue;
            };
            let name = NameOrAtom::Atom(picture.number());
            let fresh = self.enter(session, &animation, name);
            if let Some(looks) = self.get(fresh) {
                self.look_like(handle, looks);
            }
        }
        self.present(session);
    }

    fn enter(&self, session: &Session, animation: &Animation, name: NameOrAtom) -> u32 {
        let frames = animation
            .frames
            .iter()
            .map(|picture| {
                let handle = self.create(session, false);
                if let Some(cursor) = self.0.lock().all.get_mut(&handle) {
                    cursor.process = 0;
                    (cursor.mask, cursor.color) = shared_bitmaps_of(session, picture);
                    cursor.hotspot = picture.hotspot;
                    cursor.width = picture.width;
                    cursor.height = picture.height;
                    cursor.is_shared = true;
                }
                handle
            })
            .collect::<Vec<_>>();
        let Some(&first) = frames.first() else {
            return 0;
        };
        let handle = if animation.steps.is_empty() {
            first
        } else {
            self.create(session, false)
        };
        let mut state = self.0.lock();
        let first = state.all.get(&first).cloned();
        if let (Some(first), Some(cursor)) = (first, state.all.get_mut(&handle)) {
            *cursor = Cursor {
                name: Some(name),
                ..first
            };
            if !animation.steps.is_empty() {
                cursor.frames = frames;
                cursor.steps.clone_from(&animation.steps);
            }
        }
        handle
    }

    pub(crate) fn for_hit(&self, session: &Session, hit: i32) -> u32 {
        let number = match hit {
            10 | 11 => 32644,
            12 | 15 => 32645,
            13 | 17 => 32642,
            14 | 16 => 32643,
            _ => STANDARD_ARROW,
        };
        self.standard(session, standard::Picture::Pointer(number))
    }

    pub(crate) fn selected(&self) -> u32 {
        self.0.lock().choice().selected
    }

    pub(crate) fn is_shown(&self) -> bool {
        self.0.lock().choice().show_count >= 0
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.is_shown() && self.selected() != 0
    }

    pub(crate) fn select(&self, session: &Session, handle: u32) -> u32 {
        let before = {
            let mut state = self.0.lock();
            std::mem::replace(&mut state.choice_mut().selected, handle)
        };
        if before != handle {
            self.present(session);
        }
        before
    }

    pub(crate) fn show(&self, session: &Session, is_shown: bool) -> i32 {
        let (before, after) = {
            let mut state = self.0.lock();
            let choice = state.choice_mut();
            let before = choice.show_count;
            choice.show_count += if is_shown { 1 } else { -1 };
            (before, choice.show_count)
        };
        if (before >= 0) != (after >= 0) {
            self.present(session);
        }
        after
    }

    pub(crate) fn come_to(&self, session: &Session, window: u32) {
        let pointed = Pointed {
            process: process_id(),
            surface: session.windows.lock().top_level(window),
        };
        let before = self.0.lock().pointed.replace(pointed);
        if before != Some(pointed) {
            self.present(session);
        }
    }

    fn present(&self, session: &Session) {
        let pointed = self.0.lock().pointed;
        if pointed.is_some_and(|pointed| pointed.process != process_id()) {
            return;
        }
        let handle = self.selected();
        let cursor = self.is_shown().then(|| self.at_step(handle, 0)).flatten();
        let pointer = cursor
            .and_then(|cursor| {
                let pixels = Look::of(session, &cursor).map(Look::into_pixels)?;
                Some(Pointer::Picture {
                    width: cursor.width,
                    height: cursor.height,
                    hotspot: cursor.hotspot,
                    pixels: Arc::new(pixels),
                })
            })
            .unwrap_or(Pointer::Hidden);
        let surface = pointed.map(|pointed| pointed.surface);
        session.display.set_pointer(surface, pointer);
        session.input.hold(session);
    }
}

fn shared_bitmaps_of(session: &Session, picture: &Picture) -> (u32, u32) {
    let (width, height) = (picture.width, picture.height);
    let bitmap = |format: Format, pixels: &mut dyn Iterator<Item = u32>| {
        let mut surface = Surface::new(width, height, format, false);
        let positions = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        for ((x, y), pixel) in positions.zip(pixels) {
            surface.write(x, y, pixel);
        }
        session.gdi.set_stock(insert_surface(surface, false), true)
    };
    let mask = picture.mask.iter();
    (
        bitmap(
            Format::monochrome(),
            &mut mask.map(|is_set| if *is_set { 0xff_ffff } else { 0 }),
        ),
        bitmap(Format::Rgb32, &mut picture.pixels.iter().copied()),
    )
}

pub(crate) enum Look {
    Blended(Vec<u32>),
    Masked { kept: Vec<u32>, changes: Vec<u32> },
}

impl Look {
    pub(crate) fn of(session: &Session, cursor: &Cursor) -> Option<Self> {
        const WHITE: u32 = 0xff_ffff;
        let surface_of = |handle: u32| match session.gdi.get(handle)? {
            GdiObject::Bitmap(bitmap) => Some(bitmap.surface),
            _ => None,
        };
        let mask = surface_of(cursor.mask)?;
        let color = surface_of(cursor.color);
        let mask = mask.lock();
        let color = color.as_ref().map(|color| color.lock());
        let (width, height) = (cursor.width, cursor.height);
        let positions = || (0..height).flat_map(move |y| (0..width).map(move |x| (x, y)));
        if let Some(color) = color
            .as_ref()
            .filter(|color| color.format.bits() == 32)
            .filter(|color| positions().any(|(x, y)| color.read(x, y) >> 24 != 0))
        {
            let pixels = positions().map(|(x, y)| premultiplied(color.read(x, y)));
            return Some(Self::Blended(pixels.collect()));
        }
        let kept = positions().map(|(x, y)| mask.read(x, y) & WHITE).collect();
        let changes = positions()
            .map(|(x, y)| match &color {
                Some(color) => color.read(x, y) & WHITE,
                None => mask.read(x, y + height) & WHITE,
            })
            .collect();
        Some(Self::Masked { kept, changes })
    }

    pub(crate) fn into_pixels(self) -> Vec<u32> {
        const OPAQUE: u32 = 0xff00_0000;
        match self {
            Self::Blended(pixels) => pixels,
            Self::Masked { kept, changes } => kept
                .into_iter()
                .zip(changes)
                .map(|parts| match parts {
                    (0, color) => color | OPAQUE,
                    (_, 0) => 0,
                    (_, _) => OPAQUE,
                })
                .collect(),
        }
    }
}

fn premultiplied(pixel: u32) -> u32 {
    let [blue, green, red, alpha] = pixel.to_le_bytes();
    let scale = |channel: u8| ((u32::from(channel) * u32::from(alpha) + 127) / 255) as u8;
    u32::from_le_bytes([scale(blue), scale(green), scale(red), alpha])
}

const _: () = assert!(std::mem::offset_of!(CursorData, step) == 0x80);

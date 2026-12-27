use std::sync::Arc;
use std::sync::atomic::Ordering;

use rikka_nt_abi::NtStatus;
use rikka_nt_kernel::subsystem::{SharedMemory, process_id};
use rikka_nt_shared::Mutex;

use super::dc::Dc;
use super::font::LogFont;
use super::region::RegionObject;
use super::surface::{Paint, Surface};
use crate::colors::rgb;
use crate::geometry::{Point, Rect};

const HANDLE_LIMIT: usize = 0x1_0000;
const ENTRY_LEN: usize = 0x18;
const INFORMATION_LEN: usize = 0x2000;
const FIRST: usize = 0x10;
const STOCK: u32 = 0x0080_0000;

pub(crate) const COOKIE: u64 = 0x5a3c_0000_3b40_0000;

const DEFAULT_COLORS: [u32; 20] = [
    0x00_0000, 0x00_0080, 0x00_8000, 0x00_8080, 0x80_0000, 0x80_0080, 0x80_8000, 0xc0_c0c0,
    0xc0_dcc0, 0xf0_caa6, 0xf0_fbff, 0xa4_a0a0, 0x80_8080, 0x00_00ff, 0x00_ff00, 0x00_ffff,
    0xff_0000, 0xff_00ff, 0xff_ff00, 0xff_ffff,
];

const PLACES_OF_THEME: usize = 1536;

pub(crate) const SYSTEM_FONT: (i32, &str) = (-16, "MS UI Gothic");

const SCREEN_CHANGES_AT: usize = HANDLE_LIMIT * ENTRY_LEN + 0x90;
const STOCK_AT: usize = HANDLE_LIMIT * ENTRY_LEN + 0xb0;
const SHAPING_AT: usize = HANDLE_LIMIT * ENTRY_LEN + 0x94;
const DEFAULT_FONTS_AT: usize = HANDLE_LIMIT * ENTRY_LEN + 0x1e8;
const DEFAULT_FONTS: usize = 0x20;

mod entry {
    pub(super) const OBJECT: usize = 0x00;
    pub(super) const OWNER: usize = 0x08;
    pub(super) const UNIQUE: usize = 0x0c;
    pub(super) const KIND: usize = 0x0e;
    pub(super) const USER_DATA: usize = 0x10;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum Kind {
    Dc = 0x01,
    Region = 0x04,
    Bitmap = 0x05,
    Palette = 0x08,
    Font = 0x0a,
    Brush = 0x10,
    Pen = 0x30,
    ExtendedPen = 0x50,
    AttendedDc = 0x21,
    Metafile = 0x26,
    EnhancedMetafile = 0x46,
    MetafileDc = 0x66,
    ColorSpace = 0x09,
    KeptMetafile = 0x15,
}

#[derive(Clone, Debug)]
pub(crate) enum Brush {
    Null,
    Solid(u32),
    OfDc,
    Hatched { rows: [u8; 8], color: u32 },
    Pattern(Arc<Mutex<Surface>>),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Pen {
    pub(crate) style: u32,
    pub(crate) width: i32,
    pub(crate) color: Option<u32>,
    pub(crate) extended: Option<ExtendedPen>,
}

#[derive(Clone, Debug)]
pub(crate) struct ExtendedPen {
    pub(crate) brush_style: u32,
    pub(crate) hatch: u64,
    pub(crate) brush: Brush,
    pub(crate) dashes: Vec<u32>,
}

impl Pen {
    const GEOMETRIC: u32 = 0x0001_0000;

    pub(crate) fn kind(&self) -> u32 {
        self.style & 0xf
    }

    pub(crate) fn is_geometric(&self) -> bool {
        self.style & Self::GEOMETRIC != 0
    }

    pub(crate) fn dashes(&self) -> Vec<f32> {
        const COSMETIC: [&[f32]; 5] = [
            &[],
            &[18.0, 6.0],
            &[3.0, 3.0],
            &[9.0, 6.0, 3.0, 6.0],
            &[9.0, 3.0, 3.0, 3.0, 3.0, 3.0],
        ];
        const GEOMETRIC: [&[f32]; 5] = [
            &[],
            &[3.0, 1.0],
            &[1.0, 1.0],
            &[3.0, 1.0, 1.0, 1.0],
            &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        ];
        const OWN: u32 = 7;
        const ALTERNATE: u32 = 8;
        match (self.kind(), &self.extended) {
            (OWN, Some(extended)) => extended.dashes.iter().map(|len| *len as f32).collect(),
            (ALTERNATE, _) => vec![1.0, 1.0],
            (kind, _) => {
                let known = if self.is_geometric() {
                    GEOMETRIC
                } else {
                    COSMETIC
                };
                known.get(kind as usize).copied().unwrap_or(&[]).to_vec()
            }
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Bitmap {
    pub(crate) surface: Arc<Mutex<Surface>>,
    pub(crate) bounds: Rect,
    pub(crate) is_section: bool,
    pub(crate) measured: Point,
}

#[derive(Clone, Debug)]
pub(crate) struct Metafile {
    pub(crate) kind: u32,
    pub(crate) mapping: u32,
    pub(crate) size: [i32; 2],
    pub(crate) bytes: Arc<Vec<u8>>,
}

impl Bitmap {
    pub(super) fn new(surface: Surface, is_section: bool) -> Self {
        Self {
            bounds: surface.bounds(),
            surface: Arc::new(Mutex::new(surface)),
            is_section,
            measured: Point::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum GdiObject {
    Bitmap(Bitmap),
    Brush(Brush),
    Dc(Arc<Mutex<Dc>>),
    AttendedDc(Arc<Mutex<Dc>>),
    Font(LogFont),
    Palette(Arc<Mutex<Vec<u32>>>),
    Pen(Pen),
    Region(Arc<RegionObject>),
    ColorSpace(Arc<Vec<u8>>),
    Metafile(Metafile),
    Client(Kind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Process,
    Everyone,
    Stock,
    Theme,
}

impl GdiObject {
    fn kind(&self) -> Kind {
        match self {
            Self::Bitmap(_) => Kind::Bitmap,
            Self::Brush(_) => Kind::Brush,
            Self::Dc(_) => Kind::Dc,
            Self::AttendedDc(_) => Kind::AttendedDc,
            Self::Font(_) => Kind::Font,
            Self::Palette(_) => Kind::Palette,
            Self::Pen(pen) if pen.extended.is_some() => Kind::ExtendedPen,
            Self::Pen(_) => Kind::Pen,
            Self::Client(kind) => *kind,
            Self::Region(_) => Kind::Region,
            Self::ColorSpace(_) => Kind::ColorSpace,
            Self::Metafile(_) => Kind::KeptMetafile,
        }
    }
}

#[derive(Debug, Default)]
struct Slots {
    objects: Vec<Option<GdiObject>>,
    uniques: Vec<u8>,
    handles: Vec<u32>,
    owners: Vec<u32>,
    free: Vec<usize>,
    kept: Vec<usize>,
    first_kept: usize,
}

impl Slots {
    fn grow(&mut self) -> usize {
        self.objects.push(None);
        self.uniques.push(1);
        self.handles.push(0);
        self.owners.push(0);
        self.objects.len() - 1
    }

    fn keep_places(&mut self, count: usize) {
        self.first_kept = self.objects.len();
        let mut places: Vec<_> = (0..count).map(|_| self.grow()).collect();
        places.reverse();
        self.kept = places;
    }

    fn find(&self, handle: u32) -> Option<usize> {
        let index = (handle & 0xffff) as usize;
        let is_there = handle != 0 && self.handles.get(index) == Some(&handle);
        is_there.then_some(index)
    }
}

#[derive(Debug)]
pub(crate) struct Gdi {
    table: SharedMemory,
    slots: Mutex<Slots>,
    stock: Vec<u32>,
}

pub(crate) const STOCK_WHITE_BRUSH: usize = 0;
pub(crate) const STOCK_BLACK_PEN: usize = 7;
pub(crate) const STOCK_SYSTEM_FONT: usize = 13;
pub(crate) const STOCK_DEFAULT_PALETTE: usize = 15;
pub(crate) const STOCK_DEFAULT_GUI_FONT: usize = 17;
pub(crate) const STOCK_COLOR_SPACE: usize = 20;
pub(crate) const STOCK_DEFAULT_BITMAP: usize = 21;

fn usual_color_space() -> Vec<u8> {
    const LEN: usize = 0x24c;
    const SIGNATURE: u32 = 0x5053_4f43;
    const VERSION: u32 = 0x400;
    const LOGICAL_LEN: u32 = 0x248;
    const SRGB: u32 = 0x7352_4742;
    const KEEPS_PICTURES: u32 = 4;
    let words = [SIGNATURE, VERSION, LOGICAL_LEN, SRGB, KEEPS_PICTURES];
    let mut space: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    space.resize(LEN, 0);
    space
}

impl Gdi {
    pub(crate) fn new() -> Result<Self, NtStatus> {
        let mut gdi = Self {
            table: SharedMemory::new(HANDLE_LIMIT * ENTRY_LEN + INFORMATION_LEN)?,
            slots: Mutex::new(Slots {
                objects: vec![None; FIRST],
                uniques: vec![0; FIRST],
                handles: vec![0; FIRST],
                owners: vec![0; FIRST],
                free: Vec::new(),
                kept: Vec::new(),
                first_kept: 0,
            }),
            stock: Vec::new(),
        };
        gdi.stock = gdi.make_stock()?;
        gdi.slots.lock().keep_places(PLACES_OF_THEME);
        for (index, handle) in gdi.stock.iter().enumerate() {
            gdi.table.put(STOCK_AT + index * 8, u64::from(*handle));
        }
        let font = u64::from(gdi.stock(STOCK_DEFAULT_GUI_FONT));
        gdi.table.put(SHAPING_AT, 1u32);
        for index in 0..DEFAULT_FONTS {
            gdi.table.put(DEFAULT_FONTS_AT + index * 8, font);
        }
        gdi.note_screen_change();
        Ok(gdi)
    }

    pub(crate) fn note_screen_change(&self) {
        let [changes] = self.table.words(SCREEN_CHANGES_AT);
        changes.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn address(&self) -> u64 {
        self.table.address()
    }

    fn make_stock(&self) -> Result<Vec<u32>, NtStatus> {
        let solid = |level: u8| GdiObject::Brush(Brush::Solid(rgb(level, level, level)));
        let pen = |style: u32, color: Option<u32>| {
            GdiObject::Pen(Pen {
                style,
                width: 0,
                color,
                extended: None,
            })
        };
        const PEN_NULL: u32 = 5;
        let font = |height: i32, face: &str| GdiObject::Font(LogFont::new(height, face));
        let (system_height, system_face) = SYSTEM_FONT;
        let bitmap = Surface::new(1, 1, super::surface::Format::monochrome(), false);
        let objects = [
            Some(solid(255)),
            Some(solid(192)),
            Some(solid(128)),
            Some(solid(64)),
            Some(solid(0)),
            Some(GdiObject::Brush(Brush::Null)),
            Some(pen(0, Some(rgb(255, 255, 255)))),
            Some(pen(0, Some(0))),
            Some(pen(PEN_NULL, Some(0))),
            None,
            Some(font(-12, "Consolas")),
            Some(font(-12, "Consolas")),
            Some(font(-12, "MS UI Gothic")),
            Some(font(system_height, system_face)),
            Some(font(-12, "MS UI Gothic")),
            Some(GdiObject::Palette(Arc::new(Mutex::new(
                DEFAULT_COLORS.to_vec(),
            )))),
            Some(font(-12, "Consolas")),
            Some(font(-12, "MS UI Gothic")),
            Some(GdiObject::Brush(Brush::OfDc)),
            Some(pen(0, None)),
            Some(GdiObject::ColorSpace(Arc::new(usual_color_space()))),
            Some(GdiObject::Bitmap(Bitmap::new(bitmap, false))),
        ];
        objects
            .into_iter()
            .map(|object| match object {
                Some(object) => self
                    .enter(object, 0, Owner::Stock)
                    .ok_or(NtStatus::NO_MEMORY),
                None => Ok(0),
            })
            .collect()
    }

    pub(crate) fn stock(&self, index: usize) -> u32 {
        self.stock.get(index).copied().unwrap_or_default()
    }

    pub(super) fn enter(&self, object: GdiObject, user_data: u64, owner: Owner) -> Option<u32> {
        let mut slots = self.slots.lock();
        let kept = (owner == Owner::Theme).then(|| slots.kept.pop()).flatten();
        let index = kept
            .or_else(|| slots.free.pop())
            .unwrap_or_else(|| slots.grow());
        if index >= HANDLE_LIMIT {
            return None;
        }
        let kind = object.kind();
        let unique = u32::from(slots.uniques[index]);
        let mut handle = unique << 24 | (kind as u32) << 16 | index as u32;
        if matches!(owner, Owner::Stock | Owner::Theme) {
            handle |= STOCK;
        }
        slots.handles[index] = handle;
        slots.objects[index] = Some(object);
        let at = index * ENTRY_LEN;
        self.table.put(at + entry::OBJECT, 1u64);
        let owner = if owner == Owner::Process {
            process_id()
        } else {
            0
        };
        slots.owners[index] = owner;
        self.table.put(at + entry::OWNER, owner);
        self.table.put(at + entry::UNIQUE, (handle >> 16) as u16);
        self.table.put(at + entry::KIND, (kind as u32 & 0x1f) as u8);
        let mixed = if user_data == 0 {
            0
        } else {
            user_data ^ COOKIE
        };
        self.table.put(at + entry::USER_DATA, mixed);
        Some(handle)
    }

    pub(crate) fn entry(&self, handle: u32) -> [u64; 3] {
        self.table.get((handle as usize & 0xffff) * ENTRY_LEN)
    }

    pub(crate) fn shared_font(&self, font: LogFont) -> u32 {
        self.enter(GdiObject::Font(font), 0, Owner::Stock)
            .unwrap_or_default()
    }

    pub(crate) fn shared_bitmap(&self, surface: Surface) -> u32 {
        let bitmap = GdiObject::Bitmap(Bitmap::new(surface, true));
        self.enter(bitmap, 0, Owner::Theme).unwrap_or_default()
    }

    pub(super) fn shared_bitmaps(&self) -> Vec<(u32, Bitmap)> {
        let slots = self.slots.lock();
        let entries = slots.handles.iter().zip(&slots.objects);
        let mut entries = entries.skip(slots.first_kept).take(PLACES_OF_THEME);
        let mut found = Vec::new();
        while let Some((handle, Some(GdiObject::Bitmap(bitmap)))) = entries.next() {
            found.push((*handle, bitmap.clone()));
        }
        found
    }

    pub(crate) fn set_stock(&self, handle: u32, is_stock: bool) -> u32 {
        let mut slots = self.slots.lock();
        let Some(index) = slots.find(handle) else {
            return 0;
        };
        let (changed, owner) = if is_stock {
            (handle | STOCK, 0)
        } else {
            (handle & !STOCK, process_id())
        };
        slots.handles[index] = changed;
        slots.owners[index] = owner;
        let at = index * ENTRY_LEN;
        self.table.put(at + entry::OWNER, owner);
        self.table.put(at + entry::UNIQUE, (changed >> 16) as u16);
        changed
    }

    pub(crate) fn count_of(&self, process: u32) -> usize {
        let slots = self.slots.lock();
        let owners = slots.owners.iter().filter(|owner| **owner == process);
        owners.count()
    }

    pub(crate) fn forget_process(&self, process: u32) {
        let left: Vec<u32> = {
            let slots = self.slots.lock();
            let entries = slots.owners.iter().zip(&slots.handles);
            entries
                .filter(|(owner, handle)| **owner == process && **handle != 0)
                .map(|(_, handle)| *handle)
                .collect()
        };
        for handle in left {
            self.remove(handle);
        }
    }

    pub(crate) fn shared_brush(&self, color: u32) -> u32 {
        self.enter(GdiObject::Brush(Brush::Solid(color)), 0, Owner::Stock)
            .unwrap_or_default()
    }

    pub(crate) fn shared_checkered_brush(&self) -> Result<u32, NtStatus> {
        const SIDE: i32 = 8;
        const WHITE: u32 = 0xffff_ffff;
        let format = super::surface::Format::monochrome();
        let mut surface = Surface::new(SIDE, SIDE, format, false);
        for (x, y) in (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))) {
            surface.write(x, y, if (x + y) % 2 == 0 { WHITE } else { 0 });
        }
        let brush = Brush::Pattern(Arc::new(Mutex::new(surface)));
        self.enter(GdiObject::Brush(brush), 0, Owner::Stock)
            .ok_or(NtStatus::NO_MEMORY)
    }

    pub(crate) fn insert(&self, object: GdiObject, user_data: u64) -> u32 {
        self.enter(object, user_data, Owner::Process)
            .unwrap_or_else(|| {
                tracing::warn!("out of graphics handles");
                0
            })
    }

    pub(crate) fn insert_marker(&self) -> u32 {
        self.insert(GdiObject::Client(Kind::Font), 0)
    }

    pub(crate) fn get(&self, handle: u32) -> Option<GdiObject> {
        self.look(handle, |object| Some(object.clone()))
    }

    pub(super) fn look<T>(
        &self,
        handle: u32,
        find: impl FnOnce(&GdiObject) -> Option<T>,
    ) -> Option<T> {
        let slots = self.slots.lock();
        slots.objects[slots.find(handle)?].as_ref().and_then(find)
    }

    pub(crate) fn replace(&self, handle: u32, object: GdiObject) {
        let mut slots = self.slots.lock();
        if let Some(index) = slots.find(handle) {
            slots.objects[index] = Some(object);
        }
    }

    pub(crate) fn dc(&self, handle: u32) -> Option<Arc<Mutex<Dc>>> {
        self.look(handle, |object| match object {
            GdiObject::Dc(dc) | GdiObject::AttendedDc(dc) => Some(dc.clone()),
            _ => None,
        })
    }

    pub(crate) fn dc_with(&self, bitmap: u32) -> u32 {
        let contexts = {
            let slots = self.slots.lock();
            let entries = slots.objects.iter().zip(&slots.handles);
            entries
                .filter_map(|(object, handle)| match object {
                    Some(GdiObject::Dc(dc)) => Some((dc.clone(), *handle)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        contexts
            .into_iter()
            .find(|(dc, _)| dc.lock().bitmap == bitmap)
            .map_or(0, |(_, handle)| handle)
    }

    pub(crate) fn remove(&self, handle: u32) -> bool {
        if handle & STOCK != 0 {
            return true;
        }
        let mut slots = self.slots.lock();
        let Some(index) = slots.find(handle) else {
            return false;
        };
        let object = slots.objects[index].take();
        slots.handles[index] = 0;
        slots.owners[index] = 0;
        slots.uniques[index] = slots.uniques[index].wrapping_add(1).max(1);
        slots.free.push(index);
        self.table.clear(index * ENTRY_LEN, ENTRY_LEN);
        drop(slots);
        drop(object);
        true
    }
}

impl Brush {
    pub(crate) fn paint(
        &self,
        text: u32,
        background: Option<u32>,
        own: u32,
        origin: Point,
    ) -> Paint {
        match self {
            Self::Null => Paint::None,
            Self::Solid(color) => Paint::Solid(super::surface::from_color_ref(*color)),
            Self::OfDc => Paint::Solid(super::surface::from_color_ref(own)),
            Self::Hatched { rows, color } => Paint::Pattern {
                pixels: rows
                    .iter()
                    .flat_map(|row| (0..8).map(move |column| row & 0x80 >> column != 0))
                    .map(|is_set| {
                        if is_set {
                            Some(super::surface::from_color_ref(*color))
                        } else {
                            background
                        }
                    })
                    .collect(),
                width: 8,
                height: 8,
                origin,
            },
            Self::Pattern(surface) => {
                let surface = surface.lock();
                let is_monochrome = surface.format.bits() == 1;
                let pixels = (0..surface.height)
                    .flat_map(|y| (0..surface.width).map(move |x| (x, y)))
                    .map(|(x, y)| {
                        let pixel = surface.read(x, y);
                        if !is_monochrome {
                            Some(pixel)
                        } else if pixel & 0xff_ffff == 0 {
                            Some(text)
                        } else {
                            Some(background.unwrap_or(0xffff_ffff))
                        }
                    })
                    .collect();
                Paint::Pattern {
                    pixels,
                    width: surface.width,
                    height: surface.height,
                    origin,
                }
            }
        }
    }
}

use std::time::{Duration, Instant};

use rikka_nt_shared::Private;
use rikka_wayland_client::Route;
use rikka_wayland_client::wl_shm::WlShm;
use rikka_wayland_client::wl_subsurface::WlSubsurface;
use rikka_wayland_client::wl_surface::WlSurface;
use rikka_wayland_client::wp_viewport::WpViewport;

use super::buffers::Buffer;
use super::pictures::Gallery;
use super::stretch::Stretch;
use super::worker::{Error, Globals};
use crate::gdi::{Font, Glyph, LogFont, fonts};
use crate::geometry::Rect;

const ROUND: Duration = Duration::from_millis(500);

const FACE: &str = "Segoe UI";
const TEXT_HEIGHT: i32 = -14;
const PADDING: i32 = 8;
const MARGIN: i32 = 12;
const ROOM: (i32, i32) = (320, 160);

const BACKDROP: u32 = 176;
const OPAQUE: u32 = 255;

#[derive(Clone, Copy, Debug)]
struct Round {
    began: Instant,
    last: Instant,
    pictures: u32,
    longest: Duration,
}

impl Round {
    fn new(now: Instant) -> Self {
        Self {
            began: now,
            last: now,
            pictures: 0,
            longest: Duration::ZERO,
        }
    }

    fn count(&mut self, now: Instant) -> Option<String> {
        const PAUSE: Duration = Duration::from_secs(1);
        const MILLISECONDS: f64 = 1000.0;
        let gap = now - self.last;
        if gap >= PAUSE {
            *self = Self::new(now);
            return None;
        }
        self.last = now;
        self.pictures += 1;
        self.longest = self.longest.max(gap);
        let lasted = now - self.began;
        if lasted < ROUND {
            return None;
        }
        let rate = f64::from(self.pictures) / lasted.as_secs_f64();
        let longest = self.longest.as_secs_f64() * MILLISECONDS;
        *self = Self::new(now);
        Some(format!("{rate:.0} fps  max {longest:.1} ms"))
    }
}

#[derive(Debug)]
pub(super) struct Meter {
    surface: WlSurface,
    placed: WlSubsurface,
    viewport: WpViewport,
    shm: WlShm,
    route: Route,
    round: Round,
    buffers: [Option<Buffer>; 2],
}

impl Meter {
    pub(super) fn new(globals: &Globals, gallery: &Gallery, parent: &WlSurface) -> Option<Self> {
        let viewporter = globals.viewporter.as_ref()?;
        let surface = globals.compositor.create_surface();
        let nothing = globals.compositor.create_region();
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        let placed = gallery.place(&surface, parent);
        placed.set_position(MARGIN, MARGIN);
        Some(Self {
            viewport: viewporter.get_viewport(&surface),
            surface,
            placed,
            shm: globals.shm.clone(),
            route: globals.route().clone(),
            round: Round::new(Instant::now()),
            buffers: [None, None],
        })
    }

    pub(super) fn count(&mut self, area: &Rect) {
        let Some(text) = self.round.count(Instant::now()) else {
            return;
        };
        let (width, height) = ROOM;
        if area.width() < width || area.height() < height {
            return;
        }
        if let Err(error) = self.write(&text) {
            tracing::warn!(%error, "failed to write frame rate");
        }
    }

    fn write(&mut self, text: &str) -> Result<(), Error> {
        let stretch = Stretch::usual();
        let note = {
            let _shared = Private::leave();
            Note::new(text, stretch)
        };
        let mut buffer = Buffer::new(&self.shm, &self.route, note.width, note.height, true)?;
        buffer.fill(&note.pixels);
        self.surface.attach(Some(buffer.wayland()), 0, 0);
        self.surface.damage_buffer(0, 0, note.width, note.height);
        self.viewport.set_destination(
            stretch.side(note.width).max(1),
            stretch.side(note.height).max(1),
        );
        self.surface.commit();
        let [shown, before] = &mut self.buffers;
        *before = shown.replace(buffer);
        Ok(())
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.placed.destroy();
        self.surface.destroy();
    }
}

struct Note {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
}

impl Note {
    fn new(text: &str, stretch: Stretch) -> Self {
        let font = fonts().realize(LogFont::new(stretch.pixels(TEXT_HEIGHT), FACE));
        let padding = stretch.pixels(PADDING);
        let letters: Vec<_> = text.chars().map(|letter| font.letter(letter)).collect();
        let length: i32 = letters.iter().map(|(_, advance)| advance).sum();
        let (width, height) = (length + 2 * padding, font.height() + padding);
        let ground = BACKDROP << 24;
        let mut note = Self {
            width,
            height,
            pixels: vec![ground; (width * height) as usize],
        };
        let baseline = padding / 2 + font.line.ascent;
        let mut pen = padding;
        for (glyph, advance) in letters {
            note.print(&font, glyph, pen, baseline);
            pen += advance;
        }
        note
    }

    fn print(&mut self, font: &Font, glyph: Glyph, x: i32, baseline: i32) {
        let mask = font.mask(glyph);
        let rows = mask.coverage.chunks_exact(mask.width.max(1) as usize);
        for (y, row) in (baseline - mask.top..).zip(rows) {
            for (x, coverage) in (x + mask.left..).zip(row) {
                if !(0..self.width).contains(&x) || !(0..self.height).contains(&y) {
                    continue;
                }
                let coverage = u32::from(*coverage);
                let alpha = BACKDROP + (OPAQUE - BACKDROP) * coverage / OPAQUE;
                self.pixels[(y * self.width + x) as usize] =
                    alpha << 24 | coverage << 16 | coverage << 8 | coverage;
            }
        }
    }
}

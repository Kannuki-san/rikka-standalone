pub(crate) mod adjustments;
pub(crate) mod bitmaps;
pub(crate) mod blits;
pub(crate) mod capabilities;
pub(crate) mod clipping;
pub(crate) mod contexts;
mod dc;
pub(crate) mod dib;
pub(crate) mod draw;
pub(crate) mod enumeration;
pub(crate) mod figures;
mod font;
mod lines;
pub(crate) mod metafiles;
pub(crate) mod objects;
pub(crate) mod outlines;
mod pages;
pub(crate) mod palettes;
mod passing;
pub(crate) mod placement;
pub(crate) mod printing;
pub(crate) mod region;
pub(crate) mod regions;
mod rows;
mod runs;
mod shapes;
mod shown;
pub(crate) mod stream;
mod surface;
mod table;
pub(crate) mod themes;
mod tint;
pub(crate) mod typography;
pub(crate) mod writing;

pub(crate) use bitmaps::insert_surface;
pub(crate) use dc::{Canvas, Target};
pub(crate) use font::{Font, Glyph, LogFont, fonts};
pub(crate) use printing::objects as driver_objects;
pub(crate) use surface::{Format, Paint, RasterOperation, Surface, from_color_ref};
pub(crate) use table::{Brush, Gdi, GdiObject, SYSTEM_FONT};

use crate::session::Session;

fn session() -> Option<&'static Session> {
    Session::current().ok()
}

fn gdi() -> Option<&'static Gdi> {
    session().map(|session| &session.gdi)
}

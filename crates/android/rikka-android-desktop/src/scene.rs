use std::fmt;
use std::os::fd::OwnedFd;
use std::sync::Arc;

use crate::Dmabuf;

/// How the image in a buffer is turned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Transform {
    #[default]
    Normal,
    Turned90,
    Turned180,
    Turned270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

/// Runs once the compositor needs a buffer no more.
pub struct Released(pub Box<dyn FnOnce() + Send>);

impl fmt::Debug for Released {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Released").finish_non_exhaustive()
    }
}

/// What a layer shows.
#[derive(Debug)]
pub enum Contents {
    /// The same as before.
    Unchanged,
    Buffer {
        buffer: Arc<Dmabuf>,
        /// Signals once the buffer is drawn.
        acquire: Option<OwnedFd>,
        released: Released,
    },
    /// Red, green, blue and alpha, from 0 to 1, multiplied by alpha.
    Color([f32; 4]),
}

/// A layer of a window.
#[derive(Debug)]
pub struct Piece {
    /// Tells the layer from others of the window, and is the same as long as
    /// the layer is.
    pub layer: i32,
    pub contents: Contents,
    /// The part of the buffer to show: left, top, width and height.
    pub source: Option<[f64; 4]>,
    /// Where it shows in the window, in pixels: left, top, width and height.
    pub target: [i32; 4],
    pub alpha: f32,
    pub transform: Transform,
    pub is_opaque: bool,
}

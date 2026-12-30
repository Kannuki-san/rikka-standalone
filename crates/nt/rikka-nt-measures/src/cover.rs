//! Which part of a window shows pictures its program presented, rather than
//! what was painted there since.

use crate::geometry::{Rect, Region};

/// What of the client area of a window shows presented pictures.
#[derive(Clone, Debug, Default)]
pub struct Cover {
    client: Rect,
    shown: Region,
}

impl Cover {
    /// Notes that a picture was put into an area of the client area, which lies
    /// at `client` in its top-level window. Answers with the bounds of all that
    /// shows pictures now, within the client area, if that is not all of it. A
    /// client area with a new place or size shows none of the earlier ones.
    pub fn present(&mut self, client: Rect, area: Rect) -> Option<Rect> {
        if client != self.client {
            *self = Self {
                client,
                shown: Region::default(),
            };
        }
        let area = area.offset(client.origin()).intersection(&client);
        self.shown.subtract(&area);
        self.shown.add(area);
        let bounds = self.shown.bounds();
        (bounds != client).then(|| bounds.offset(client.origin().negated()))
    }

    /// Notes that an area of the top-level window was painted over.
    pub fn paint(&mut self, area: &Rect) {
        self.shown.subtract(area);
    }
}

use rikka_image_edit::Imaging;

use crate::Told;

type Opening<T> = Box<dyn FnOnce() -> Told<T> + Send>;

/// What a workshop draws with. It is opened once, by the first order that needs it.
pub struct Engine<T> {
    opening: Option<Opening<T>>,
    opened: Told<T>,
}

impl<T> Engine<T> {
    pub fn new(open: impl FnOnce() -> Told<T> + Send + 'static) -> Engine<T> {
        Engine {
            opening: Some(Box::new(open)),
            opened: Err("no GPU to draw with".to_owned()),
        }
    }

    pub fn get(&mut self) -> Told<&mut T> {
        if let Some(open) = self.opening.take() {
            self.opened = open().map_err(|reason| format!("no GPU to draw with: {reason}"));
        }
        self.opened.as_mut().map_err(|reason| reason.clone())
    }
}

impl Engine<Imaging> {
    /// Waits until the GPU has finished what was asked of it.
    pub fn rest(self) {
        if let Ok(imaging) = self.opened
            && let Err(error) = imaging.compute().wait_idle()
        {
            tracing::warn!(%error, "the workshop's GPU work did not finish");
        }
    }
}

impl<T> std::fmt::Debug for Engine<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Engine")
            .field("is_open", &self.opened.is_ok())
            .finish_non_exhaustive()
    }
}

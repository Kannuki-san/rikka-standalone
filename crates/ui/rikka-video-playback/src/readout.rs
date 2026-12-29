use std::time::Instant;

use rikka_types::Rect;
use rikka_ui::{
    Element, Family, MeasureSpec, PaintCtx, TextRun, View, Widget, measure_text, palette,
};
use rikka_video_project::Timecode;

use crate::transport::Transport;

const TEXT: f32 = 12.0;

/// The time at the playhead and the length of the program, running along while it plays.
#[derive(Debug)]
pub struct Readout {
    transport: Transport,
    end: i64,
    counts_frames: bool,
}

impl Readout {
    #[must_use]
    pub fn new(transport: Transport, end: i64) -> Readout {
        Readout {
            transport,
            end,
            counts_frames: false,
        }
    }

    /// Tells the number of the frame beside its time.
    #[must_use]
    pub fn with_frames(mut self) -> Readout {
        self.counts_frames = true;
        self
    }

    fn label(&self, frame: i64) -> String {
        let rate = self.transport.rate();
        let (now, end) = (
            Timecode::from_frame(frame, rate),
            Timecode::from_frame(self.end, rate),
        );
        match self.counts_frames {
            true => format!("{now} / {end}    {frame} / {}", self.end),
            false => format!("{now} / {end}"),
        }
    }

    fn run(label: String) -> TextRun {
        TextRun::new(label, TEXT)
            .family(Family::Monospace)
            .no_wrap()
    }
}

impl Widget for Readout {
    type State = ();

    fn paint(&self, (): &mut (), ctx: &mut PaintCtx<'_>) {
        if self.transport.is_playing() {
            ctx.request_frame();
        }
        let frame = self.transport.exact(Instant::now()).floor() as i64;
        let run = Readout::run(self.label(frame));
        let bounds = ctx.bounds();
        let height = measure_text(&run, None).height;
        let line = Rect::new(
            bounds.x(),
            bounds.center().y - height / 2.0,
            bounds.width(),
            height,
        );
        ctx.draw_text(line, run, palette().text);
    }

    fn measure(&self) -> Option<MeasureSpec> {
        let widest = self
            .label(self.end)
            .replace(|digit: char| digit.is_ascii_digit(), "0");
        Some(MeasureSpec::text(Readout::run(widest)))
    }

    fn same(&self, other: &Readout) -> bool {
        self.transport == other.transport
            && self.end == other.end
            && self.counts_frames == other.counts_frames
    }
}

impl View for Readout {
    fn build(self) -> Element {
        Element::new(self)
    }
}

use std::sync::Arc;

use rikka_app::prelude::*;
use rikka_ui::{Action, ComputedImage, ImageSource};
use rikka_video_playback::{Preview, Transport};
use rikka_video_project::Project;
use rikka_video_render::Request;

const MARGIN: f32 = 24.0;

/// The program at the playhead, or the frame an export has come to.
pub(crate) struct Stage {
    pub(crate) project: Arc<Project>,
    pub(crate) preview: Preview,
    pub(crate) transport: Transport,
    pub(crate) rendering: Option<ComputedImage>,
    pub(crate) on_point: Action<(Point,)>,
}

impl std::fmt::Debug for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stage").finish_non_exhaustive()
    }
}

impl Stage {
    fn frame(&self, bounds: Rect) -> (Rect, f32) {
        let format = self.project.format();
        let (width, height) = (format.width.max(1) as f32, format.height.max(1) as f32);
        let room = |length: f32| (length - MARGIN * 2.0).max(1.0);
        let scale = (room(bounds.width()) / width).min(room(bounds.height()) / height);
        let (across, down) = (width * scale, height * scale);
        let center = bounds.center();
        let frame = Rect::new(center.x - across / 2.0, center.y - down / 2.0, across, down);
        (frame, scale)
    }
}

impl Widget for Stage {
    type State = ();

    fn paint(&self, (): &mut (), ctx: &mut PaintCtx<'_>) {
        if self.transport.is_playing() {
            ctx.request_frame();
        }
        let (frame, scale) = self.frame(ctx.bounds());
        let frame = ctx.snap_rect(frame);
        ctx.draw_quad(Quad::new(frame).fill(Color::BLACK));
        if let Some(rendering) = &self.rendering
            && rendering.size().is_some()
        {
            return ctx.draw_image(frame, ImageSource::Computed(rendering.clone()));
        }
        self.preview.watch(ctx.handle());
        let request = Request::new(Arc::clone(&self.project), self.transport.frame())
            .scale(scale * ctx.scale())
            .playing(self.transport.playing())
            .media_round(self.preview.media_round());
        self.preview.submit(request);
        if let Some(picture) = self.preview.picture() {
            ctx.draw_image(frame, picture);
        }
    }

    fn event(&self, (): &mut (), event: &Event, ctx: &mut EventCtx<'_>) {
        if let Event::PointerPressed {
            position,
            button: PointerButton::Primary,
            ..
        } = *event
        {
            let (frame, scale) = self.frame(ctx.bounds());
            if frame.contains(position) {
                let at = Point::new(
                    (position.x - frame.x()) / scale,
                    (position.y - frame.y()) / scale,
                );
                ctx.act(&self.on_point, (at,));
            }
        }
    }
}

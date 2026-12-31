use rikka_theme::Corner;
use rikka_ui::{Behavior, Element, Layout, Length, PaintCtx, Quad, View, Widget, motion};

const HOVERED: &str = "stash.hovered";

struct Highlight;

pub(super) fn highlight(child: impl View) -> Element {
    Element::with_children(Highlight, vec![child.build()])
}

impl Widget for Highlight {
    type State = ();

    fn layout(&self) -> Layout {
        Layout::column().width(Length::FILL)
    }

    fn paint(&self, (): &mut (), ctx: &mut PaintCtx<'_>) {
        let hovered = ctx.progress(HOVERED, ctx.hovered(), motion::HOVER, motion::HOVER);
        if hovered > 0.0 {
            let layer = ctx.theme().hover_layer().scale_alpha(hovered);
            ctx.draw_quad(Quad::new(ctx.bounds()).fill(layer).radius(Corner::Item));
        }
    }

    fn behavior(&self, (): &()) -> Behavior {
        Behavior::TRACKS_HOVER
    }

    fn debug_name(&self) -> &'static str {
        "IslandHighlight"
    }
}

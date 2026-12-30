use rikka_ui::{
    Align, Color, CornerRadii, Element, Layout, PaintCtx, Quad, Style, Styled, View, Widget,
};

pub(crate) struct Tile {
    child: Option<Element>,
    color: Color,
    style: Style,
}

pub(crate) fn tile(child: impl View, color: Color) -> Tile {
    Tile {
        child: Some(child.build()),
        color,
        style: Style::default(),
    }
}

impl Widget for Tile {
    type State = ();

    fn layout(&self) -> Layout {
        let mut layout = Layout {
            align_items: Some(Align::Center),
            ..Layout::DEFAULT
        };
        self.style.apply(&mut layout);
        layout
    }

    fn paint(&self, (): &mut (), ctx: &mut PaintCtx<'_>) {
        ctx.draw_quad(
            Quad::new(ctx.bounds())
                .fill(self.color)
                .radius(CornerRadii::uniform(0.0)),
        );
    }

    fn same(&self, other: &Self) -> bool {
        self.color == other.color && self.style == other.style
    }
}

impl std::fmt::Debug for Tile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Tile").finish_non_exhaustive()
    }
}

impl View for Tile {
    fn build(mut self) -> Element {
        let children = self.child.take().into_iter().collect();
        Element::with_children(self, children)
    }
}

impl Styled for Tile {
    fn style_mut(&mut self) -> &mut Style {
        &mut self.style
    }
}

use rikka_symbols::MaterialSymbol;
use rikka_ui::text::{Label, TextStyled, text};
use rikka_ui::{
    Align, Corner, Element, Handler, Inset, IntoHandler, Length, Space, Styled, View, palette,
};

use crate::blocks::container::container;
use crate::blocks::flex::row_of;
use crate::media::icon::icon;

const CHEVRON: f32 = 20.0;

/// The way from a root page down to the page shown, whose earlier steps lead back.
#[must_use]
pub struct Breadcrumbs {
    steps: Vec<Label>,
    on_climb: Option<Handler<(usize,)>>,
}

/// Draws `steps` from the root to the page shown, which is the last one.
pub fn breadcrumbs<L: Into<Label>>(steps: impl IntoIterator<Item = L>) -> Breadcrumbs {
    Breadcrumbs {
        steps: steps.into_iter().map(Into::into).collect(),
        on_climb: None,
    }
}

impl Breadcrumbs {
    /// Answers a press on an earlier step with its depth, `0` being the root.
    pub fn on_climb<Marker>(mut self, on_climb: impl IntoHandler<(usize,), (), Marker>) -> Self {
        self.on_climb = Some(on_climb.into_handler());
        self
    }
}

impl std::fmt::Debug for Breadcrumbs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Breadcrumbs")
            .field("steps", &self.steps)
            .finish_non_exhaustive()
    }
}

impl View for Breadcrumbs {
    fn build(self) -> Element {
        let Breadcrumbs { steps, on_climb } = self;
        let last = steps.len().saturating_sub(1);
        let mut children = Vec::with_capacity(steps.len() * 2);
        for (depth, step) in steps.into_iter().enumerate() {
            let title = text(step).title().bold().no_wrap();
            if depth == last {
                children.push(title.shrink(1.0).build());
                continue;
            }
            let crumb = container(title.muted())
                .radius(Corner::Item)
                .padding(Inset::xy(Space::TIGHT, Space::NONE));
            children.push(match &on_climb {
                Some(climb) => crumb
                    .on_press(climb.clone().map(move |()| (depth,)))
                    .build(),
                None => crumb.build(),
            });
            children.push(
                icon(MaterialSymbol::CHEVRON_RIGHT)
                    .extent(Length::px(CHEVRON))
                    .color(palette().text_muted)
                    .build(),
            );
        }
        row_of(children)
            .gap(Space::TIGHT)
            .align_items(Align::Center)
            .fill_width()
            .build()
    }
}

use ade_picture_tools::{Framing, Grid, Panel, Showing, ViewOrder};
use rikka_image_edit::{Picture, Resampling};

use rikka_tool::Reply;

use crate::activity::Activity;
use crate::desk::Desk;
use crate::held::Held;
use crate::pixels::{clipped, rgba, whole};
use crate::{Told, layers};

struct ViewRequest {
    name: String,
    framing: Framing,
    layer: Option<rikka_paint_document::LayerId>,
    grid: Option<u32>,
    outline: bool,
    compare: bool,
}

impl Desk {
    pub(crate) fn view(&mut self, index: usize, order: &ViewOrder) -> Told<Reply> {
        let request = self.view_request(index, order)?;
        self.tell(Activity::Looks(request.framing.region));
        render_view(&self.pictures[index], &request)
    }

    fn view_request(&self, index: usize, order: &ViewOrder) -> Told<ViewRequest> {
        let document = self.pictures[index].document();
        let (width, height) = (document.width(), document.height());
        let region = match order.region {
            Some(region) => clipped(region, width, height)?,
            None => whole(width, height),
        };
        if order.compare && order.layer.is_some() {
            return Err("compare shows the whole visible picture; leave out `layer`".to_owned());
        }
        let layer = order
            .layer
            .as_ref()
            .map(|request| layers::find(&document.layers(), request).map(|layer| layer.id))
            .transpose()?;
        let framing = Framing::fit(region, order.longest, if order.compare { 2 } else { 1 });
        let grid = match order.grid {
            None => None,
            Some(Grid::Auto) => Some(framing.grid_step(None)?),
            Some(Grid::Every(step)) => Some(framing.grid_step(Some(step))?),
        };
        Ok(ViewRequest {
            name: self.handle(index),
            framing,
            layer,
            grid,
            outline: order.selection.unwrap_or(true),
            compare: order.compare,
        })
    }
}

fn render_view(held: &Held, request: &ViewRequest) -> Told<Reply> {
    let document = held.document();
    let now = held.picture(request.layer)?;
    let framing = request.framing;
    let resampling = match framing.enlarges() {
        true => Resampling::Nearest,
        false => Resampling::BicubicSmoother,
    };
    let size = (framing.width, framing.height);
    let mut panels = Vec::new();
    if request.compare {
        let before: &Picture = held.before.as_ref().ok_or(
            "nothing has been changed through these tools in this document yet, so there is no before",
        )?;
        if before.dimensions() != now.dimensions() {
            return Err(format!(
                "the last change resized the canvas from {}×{} to {}×{}; view each state instead of comparing",
                before.width(),
                before.height(),
                now.width(),
                now.height()
            ));
        }
        panels.push(Panel {
            label: Some("before".to_owned()),
            rgba: rgba(before, framing.region, size, resampling)?,
        });
    }
    panels.push(Panel {
        label: request.compare.then(|| "after".to_owned()),
        rgba: rgba(&now, framing.region, size, resampling)?,
    });
    let selection = document.selection();
    let outline = match request.outline && !selection.is_empty() {
        true => selection.outline(),
        false => Vec::new(),
    };
    let compare = match request.compare {
        true => " Left is before the last change made through these tools, right is now.",
        false => "",
    };
    let grid = request
        .grid
        .map(|step| format!(" Grid lines every {step} px, labelled in document coordinates."))
        .unwrap_or_default();
    let outlined = match outline.is_empty() {
        true => "",
        false => " The selection is outlined in black and white dashes.",
    };
    let text = format!(
        "\"{}\"{}: {}.{compare}{grid}{outlined}",
        request.name,
        match request.layer {
            Some(layer) => format!(" layer {} alone", layer.index()),
            None => String::new(),
        },
        framing.mapping()
    );
    Showing {
        framing,
        panels,
        grid: request.grid,
        outline,
        text,
    }
    .reply()
}

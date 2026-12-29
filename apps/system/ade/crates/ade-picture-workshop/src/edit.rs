use ade_picture_tools::{Change, Drawing, EditOrder, Rect, Step};
use ade_shaders::kept;
use rikka_figure::Lettering;
use rikka_paint_document::{Layer, PixelChange};
use rikka_tool::Reply;

use crate::Told;
use crate::compose::{Composed, Refusal, compose};
use crate::desk::Desk;
use crate::layers::{LayerTree, shown_name};
use crate::selection::told as selection_told;

impl Desk {
    pub(crate) fn edit(&mut self, index: usize, order: EditOrder) -> Told<Reply> {
        let EditOrder { name, steps, view } = order;
        let lists = steps
            .iter()
            .any(|step| matches!(step.change, Change::Layer(_)));
        let codes = codes(&steps);
        let held = &mut self.pictures[index];
        let before = held.composite().ok();
        let chosen = held.chosen;
        let composed = held.change(|document| {
            document.compose(&name, |document| {
                compose(document, steps, chosen, &Lettering::default().font)
            })
        });
        let (Composed { notes, chosen }, change) =
            composed.map_err(|Refusal(reason)| format!("Nothing was changed.\n{reason}"))?;
        held.chosen = chosen.or(change.layer).or(held.chosen);
        if !change.history {
            return Ok(Reply::new(format!(
                "Nothing changed: \"{name}\" left the picture as it was."
            )));
        }

        let after = held.composite().ok();
        let reached = match (&before, &after) {
            (Some(before), Some(after)) => after.changed_area(before).ok(),
            _ => None,
        };
        let changed = reached.flatten().map(|[left, top, width, height]| Rect {
            left,
            top,
            width,
            height,
        });
        if change.pixels != PixelChange::Unchanged {
            held.before = before;
        }

        let history = held.document().history();
        let mut parts = vec![format!(
            "Done: \"{name}\" is history entry {} of {}. The canvas is {}×{}; selection {}.",
            history.current(),
            history.actions().len().saturating_sub(1),
            held.document().width(),
            held.document().height(),
            selection_told(held.document().selection())
        )];
        match (change.pixels, reached, changed) {
            (PixelChange::Unchanged, _, _) => {}
            (_, _, Some(at)) => parts.push(format!(
                "The picture changed within [{}, {}, {}, {}].",
                at.left, at.top, at.width, at.height
            )),
            (_, Some(None), None) => parts.push(
                "No pixel of the picture looks different: what was drawn is covered, transparent or off the canvas."
                    .to_owned(),
            ),
            (_, _, None) => {}
        }
        parts.extend(notes);
        for code in &codes {
            parts.push(kept(&self.works, &name, code));
        }
        if lists {
            let layers = held.document().layers();
            let chosen = held
                .chosen
                .and_then(|chosen| Layer::find(&layers, chosen))
                .map(|layer| format!("Chosen: {} \"{}\"", layer.id.index(), shown_name(layer)))
                .unwrap_or_default();
            parts.push(format!(
                "Layers now, top first:\n{}{chosen}",
                LayerTree(&layers)
            ));
        }
        parts.extend(self.keep(index));
        self.show(changed);
        let text = parts.join("\n");
        let Some(view) = view else {
            return Ok(Reply::new(text));
        };
        Ok(match self.view(index, &view) {
            Ok(shown) => shown.prefaced(&format!("{text}\n")),
            Err(reason) => Reply::new(format!(
                "{text}\nThe change landed but is not shown: {reason}."
            )),
        })
    }
}

/// The code written out in these steps.
fn codes(steps: &[Step]) -> Vec<String> {
    let drawn = steps.iter().filter_map(|step| match &step.change {
        Change::Draw(draw) => Some(&draw.drawing),
        _ => None,
    });
    drawn
        .filter_map(|drawing| match drawing {
            Drawing::Shader(order) => order.written(),
            _ => None,
        })
        .fold(Vec::new(), |mut codes, code| {
            if !codes.iter().any(|known| known == code) {
                codes.push(code.to_owned());
            }
            codes
        })
}

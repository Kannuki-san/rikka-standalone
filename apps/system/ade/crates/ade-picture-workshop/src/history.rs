use ade_picture_tools::HistoryOrder;
use rikka_paint_document::{Edit, Layer};
use rikka_tool::Reply;

use crate::desk::Desk;
use crate::held::entry;
use crate::selection::told as selection_told;
use crate::{Told, words};

impl Desk {
    pub(crate) fn travel(&mut self, index: usize, order: HistoryOrder) -> Told<Reply> {
        let name = self.handle(index);
        let history = self.pictures[index].document().history();
        let (current, last) = (history.current(), history.actions().len() - 1);
        let target = match order {
            HistoryOrder::List => {
                let entries: String = history
                    .actions()
                    .iter()
                    .enumerate()
                    .map(|(at, done)| {
                        let mark = if at == current { "*" } else { "" };
                        format!("\n{at}{mark} {}", entry(done))
                    })
                    .collect();
                return Ok(Reply::new(format!(
                    "History of \"{name}\", oldest first (* current):{entries}"
                )));
            }
            HistoryOrder::Undo(steps) => current.saturating_sub(steps as usize),
            HistoryOrder::Redo(steps) => (current + steps as usize).min(last),
            HistoryOrder::Revisit(target) if target > last => {
                return Err(format!(
                    "there is no entry {target}; the history runs 0–{last}"
                ));
            }
            HistoryOrder::Revisit(target) => target,
        };
        if target == current {
            return Err(match order {
                HistoryOrder::Undo(_) => "there is nothing to undo".to_owned(),
                HistoryOrder::Redo(_) => "there is nothing to redo".to_owned(),
                _ => format!("the picture is already at entry {current}"),
            });
        }

        let held = &mut self.pictures[index];
        let before = held.composite().ok();
        let change = held
            .change(|document| document.apply(&Edit::Revisit(target)))
            .map_err(words)?;
        held.before = before;
        let layers = held.document().layers();
        held.chosen = change
            .layer
            .or(held.chosen)
            .filter(|chosen| Layer::find(&layers, *chosen).is_some())
            .or_else(|| layers.first().map(|layer| layer.id));
        let history = held.document().history();
        let mut text = format!(
            "Now at history entry {} of {last}, \"{}\". The canvas is {}×{}; selection {}.",
            history.current(),
            entry(&history.actions()[history.current()]),
            held.document().width(),
            held.document().height(),
            selection_told(held.document().selection())
        );
        if let Some(note) = self.keep(index) {
            text.push('\n');
            text.push_str(&note);
        }
        self.show(None);
        Ok(Reply::new(text))
    }
}

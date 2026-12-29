use std::fmt::{self, Write};

use rikka_paint_document::Layer;
use rikka_tool::Reply;

use crate::desk::Desk;
use crate::held::{Held, entry};
use crate::layers::{LayerTree, shown_name};
use crate::selection::told as selection_told;

const RECENT: usize = 6;

impl Desk {
    pub(crate) fn describe(&self, index: usize) -> Reply {
        let mut text = String::new();
        if let Err(error) = self.write_description(&mut text, index) {
            tracing::error!(%error, "a description was not written");
        }
        Reply::new(text)
    }

    fn write_description(&self, out: &mut String, index: usize) -> fmt::Result {
        let handles = self.handles();
        writeln!(out, "Open pictures (* the one you work on):")?;
        for (at, (held, handle)) in self.pictures.iter().zip(&handles).enumerate() {
            let mark = if at == self.active { "*" } else { " " };
            writeln!(out, "{mark} {handle}: {}", line(held))?;
        }
        let held = &self.pictures[index];
        let layers = held.document().layers();
        writeln!(
            out,
            "\n{}, layers top first (index \"name\" kind, then any of Background, hidden, opacity, blend, clipped, masked):",
            handles[index]
        )?;
        write!(out, "{}", LayerTree(&layers))?;
        let chosen = held.chosen.and_then(|chosen| Layer::find(&layers, chosen));
        if let Some(layer) = chosen {
            writeln!(
                out,
                "Chosen layer: {} \"{}\"",
                layer.id.index(),
                shown_name(layer)
            )?;
        }
        writeln!(
            out,
            "Selection: {}",
            selection_told(held.document().selection())
        )?;
        let history = held.document().history();
        let (actions, current) = (history.actions(), history.current());
        let last = actions.len() - 1;
        write!(out, "History: at entry {current} of {last}; latest:")?;
        for (at, action) in actions
            .iter()
            .enumerate()
            .skip(last.saturating_sub(RECENT - 1))
        {
            let mark = if at == current { "*" } else { "" };
            let separator = if at == last { "" } else { ";" };
            write!(out, " {at}{mark} \"{}\"{separator}", entry(action))?;
        }
        Ok(())
    }
}

fn line(held: &Held) -> String {
    let document = held.document();
    let profile = document
        .profile()
        .and_then(|profile| profile.name())
        .unwrap_or("untagged (sRGB)");
    format!(
        "{}×{}, {profile}, {}",
        document.width(),
        document.height(),
        document.format().name()
    )
}

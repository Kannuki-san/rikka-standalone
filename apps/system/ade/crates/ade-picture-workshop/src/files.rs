use std::path::Path;

use ade_bench::replaceable;
use ade_picture_tools::{LayerRef, NewOrder, SaveOrder};
use ade_works::WorkingFile;
use rikka_paint_document::{Blank, Document, FileFormat, Saved, Saving};
use rikka_tool::Reply;

use crate::desk::Desk;
use crate::held::Held;
use crate::layers::{find, shown_name};
use crate::{Told, words};

const FIRST_LAYER: &str = "Layer 1";

const LONGEST_PSD: u32 = 30_000;

impl Desk {
    fn planned(&self, stem: &str, (width, height): (u32, u32)) -> WorkingFile {
        let extension = match width.max(height) > LONGEST_PSD {
            true => "psb",
            false => "psd",
        };
        WorkingFile::planned(&self.works, stem, extension, |path| {
            self.pictures.iter().any(|held| held.file.path() == path)
        })
    }

    pub(crate) fn begin(&mut self, order: &NewOrder) -> Told<Reply> {
        let imaging = self.imaging()?;
        let blank = Blank::new(order.width, order.height)
            .resolution(order.resolution)
            .backdrop(order.backdrop)
            .layer_name(FIRST_LAYER.to_owned());
        let document = Document::new_blank(&blank, &imaging).map_err(words)?;
        let file = self.planned(&order.name, (order.width, order.height));
        let index = self.hold(Held::new(document, file, None));
        let note = self.keep(index);
        self.show(None);
        Ok(self.introduced(index, note))
    }

    pub(crate) fn take(&mut self, path: &Path) -> Told<Reply> {
        let imaging = self.imaging()?;
        let known = self
            .pictures
            .iter()
            .position(|held| held.file.is_at(path) || held.source.as_deref() == Some(path));
        if let Some(index) = known {
            self.active = index;
            self.pictures[index].catch_up(&imaging)?;
            self.show(None);
            return Ok(self.introduced(index, None));
        }
        let own = self
            .works
            .holds(path)
            .then(|| WorkingFile::found(path.to_owned()));
        let document = Document::open(path, &imaging).map_err(words)?;
        let held = match own {
            Some(file) => Held::new(document, file, None),
            None => {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let file = self.planned(&stem, (document.width(), document.height()));
                Held::new(document, file, Some(path.to_owned()))
            }
        };
        let index = self.hold(held);
        self.show(None);
        Ok(self.introduced(index, None))
    }

    fn introduced(&self, index: usize, note: Option<String>) -> Reply {
        let held = &self.pictures[index];
        let file = held.file.path().display();
        let kept = match &held.source {
            Some(source) => format!(
                "Changes go to the working file {file}; {} stays as it is.",
                source.display()
            ),
            None => format!("Every change is kept in {file}."),
        };
        let described = self.describe(index).appended(&format!("\n{kept}"));
        match note {
            Some(note) => described.appended(&format!("\n{note}")),
            None => described,
        }
    }

    pub(crate) fn save(&mut self, index: usize, order: &SaveOrder) -> Told<Reply> {
        let held = &mut self.pictures[index];
        if order.path == held.file.path() {
            return Err(format!(
                "{} is the working file, which holds every change already; give another path",
                order.path.display()
            ));
        }
        replaceable(&order.path, order.overwrite)?;
        if let Some(layer) = &order.layer {
            return write_alone(held, layer, &order.path);
        }
        let saving = match order.quality {
            Some(quality) => Saving::new().quality(quality),
            None => Saving::new(),
        };
        Ok(Reply::new(match held.save(&order.path, &saving)? {
            Saved::Document => format!("Saved to {}.", order.path.display()),
            Saved::Copy => format!(
                "Saved a flattened copy to {}; the layers stay in {}.",
                order.path.display(),
                held.source
                    .as_deref()
                    .filter(|_| !held.file.is_written())
                    .unwrap_or(held.file.path())
                    .display()
            ),
        }))
    }

    pub(crate) fn close(&mut self, index: usize) -> Told<Reply> {
        let name = self.handle(index);
        let held = self.pictures.remove(index);
        if self.active >= index {
            self.active = self.active.saturating_sub(1);
        }
        self.show(None);
        Ok(Reply::new(match held.file.is_written() {
            true => format!(
                "Closed \"{name}\"; it stays in {}.",
                held.file.path().display()
            ),
            false => format!("Closed \"{name}\", which was never changed."),
        }))
    }
}

fn write_alone(held: &Held, layer: &LayerRef, path: &Path) -> Told<Reply> {
    if let Some(FileFormat::Photoshop { .. }) = FileFormat::for_path(path) {
        return Err("one layer is written as a flat picture; end `path` in .png".to_owned());
    }
    let layers = held.document().layers();
    let layer = find(&layers, layer)?;
    held.picture(Some(layer.id))?.save(path).map_err(words)?;
    Ok(Reply::new(format!(
        "Saved \"{}\" alone to {}, on a clear canvas of {}×{}.",
        shown_name(layer),
        path.display(),
        held.document().width(),
        held.document().height()
    )))
}

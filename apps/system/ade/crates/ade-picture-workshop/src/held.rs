use std::cell::OnceCell;
use std::path::{Path, PathBuf};

use ade_works::{WorkingFile, Works};
use rikka_format::display_file_name;
use rikka_image_edit::{Imaging, Picture};
use rikka_paint_document::{Action, Document, Layer, LayerId, LayerKind, Saved, Saving};
use rikka_types::Color;

use crate::{Told, words};

/// One open picture and its working file.
pub(crate) struct Held {
    pub(crate) name: String,
    document: Document,
    composite: OnceCell<Picture>,
    pub(crate) file: WorkingFile,
    /// The file it was opened from, which is never written to.
    pub(crate) source: Option<PathBuf>,
    pub(crate) before: Option<Picture>,
    pub(crate) chosen: Option<LayerId>,
    /// It was read again since the agent last heard of it.
    pub(crate) has_news: bool,
}

impl Held {
    pub(crate) fn new(document: Document, file: WorkingFile, source: Option<PathBuf>) -> Held {
        Held {
            name: display_file_name(source.as_deref().unwrap_or(file.path())),
            chosen: first_layer(&document),
            document,
            composite: OnceCell::new(),
            file,
            source,
            before: None,
            has_news: false,
        }
    }

    pub(crate) fn document(&self) -> &Document {
        &self.document
    }

    /// Changes the document, after which its layers are put together anew.
    pub(crate) fn change<T>(&mut self, change: impl FnOnce(&mut Document) -> T) -> T {
        self.composite.take();
        change(&mut self.document)
    }

    /// All visible layers, put together once after every change.
    pub(crate) fn composite(&self) -> Told<Picture> {
        if let Some(picture) = self.composite.get() {
            return Ok(picture.clone());
        }
        let picture = self.document.composite().map_err(words)?;
        Ok(self.composite.get_or_init(|| picture).clone())
    }

    /// One layer by itself, or all visible ones.
    pub(crate) fn picture(&self, layer: Option<LayerId>) -> Told<Picture> {
        let Some(id) = layer else {
            return self.composite();
        };
        let layers = self.document.layers();
        let is_pixels =
            Layer::find(&layers, id).is_some_and(|layer| layer.kind == LayerKind::Pixel);
        match is_pixels {
            true => self.document.layer_picture(id),
            false => self.document.alone(id),
        }
        .map_err(words)
    }

    /// The color of a square around a pixel.
    pub(crate) fn sample(
        &mut self,
        (x, y): (u32, u32),
        size: u32,
        layer: Option<LayerId>,
    ) -> Told<Color> {
        self.document.sample(x, y, size, layer).map_err(words)
    }

    pub(crate) fn save(&mut self, path: &Path, saving: &Saving) -> Told<Saved> {
        self.document.save(path, saving).map_err(words)
    }

    pub(crate) fn keep(&mut self, works: &Works) -> Option<String> {
        let document = &mut self.document;
        self.file.write(works, |path| {
            let saved = document.save(path, &Saving::new());
            saved.map(drop).map_err(words)
        })
    }

    /// Reads the working file again when another program wrote to it.
    pub(crate) fn catch_up(&mut self, imaging: &Imaging) -> Told<bool> {
        let Some(now) = self.file.changed() else {
            return Ok(false);
        };
        let document = Document::open(self.file.path(), imaging).map_err(|error| {
            format!(
                "another program changed {} and it can no longer be read: {error}",
                self.file.path().display()
            )
        })?;
        self.before = self.composite().ok();
        self.chosen = first_layer(&document);
        self.change(|held| *held = document);
        self.file.read_again(now);
        self.has_news = true;
        Ok(true)
    }
}

fn first_layer(document: &Document) -> Option<LayerId> {
    document.layers().first().map(|layer| layer.id)
}

pub(crate) fn entry(action: &Action) -> String {
    match action {
        Action::Open => "Opened".to_owned(),
        Action::New => "New".to_owned(),
        Action::Batch(name) => name.clone(),
        _ => "Changed".to_owned(),
    }
}

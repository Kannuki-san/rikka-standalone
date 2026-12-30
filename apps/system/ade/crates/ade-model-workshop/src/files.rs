use std::path::Path;
use std::sync::Arc;

use ade_bench::make_room;
use ade_model_bodies::Body;
use ade_model_project::Project;
use ade_model_tools::{ExportOrder, NewOrder, OpenOrder, SaveOrder, Start};
use ade_model_view::template;
use rikka_model::rk3d::FromFile;
use rikka_model::{ModelFile, Warning};
use rikka_rk3d::{
    Document, EXTENSION, ElementRef, Key, ModelId, ModelInfo, ModelKind, Owner, TextureSlot,
};
use rikka_tool::Reply;

use crate::workshop::Desk;
use crate::{Told, listed, words};

const MOST_WARNINGS: usize = 12;
const PICTURE: &str = "psd";

fn is_own(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == EXTENSION)
}

fn told(warnings: &[Warning]) -> String {
    if warnings.is_empty() {
        return String::new();
    }
    let mut lines: Vec<String> = warnings
        .iter()
        .map(|warning| format!("- {warning}"))
        .collect();
    lines.dedup();
    let more = lines.len().saturating_sub(MOST_WARNINGS);
    lines.truncate(MOST_WARNINGS);
    if more > 0 {
        lines.push(format!("- and {more} more"));
    }
    format!("\nWhat did not come along:\n{}", lines.join("\n"))
}

impl Desk {
    fn may_leave(&self, discard: bool) -> Told<()> {
        match self.is_modified() && !discard {
            true => Err(
                "the open model has unsaved changes; save it first, or say to discard them"
                    .to_owned(),
            ),
            false => Ok(()),
        }
    }

    pub(crate) fn begin(&mut self, order: &NewOrder) -> Told<Reply> {
        self.may_leave(false)?;
        if !is_own(&order.path) {
            return Err(format!("`path` has to end in .{EXTENSION}"));
        }
        if order.path.exists() {
            return Err(format!("{} exists already", order.path.display()));
        }
        let body = match order.body {
            Start::Female => Some(Body::Female),
            Start::Male => Some(Body::Male),
            Start::None => None,
        };
        let document = match body {
            Some(body) => body.figure(order.name.as_str()).map_err(words)?,
            None => {
                let kind = order.kind.unwrap_or(ModelKind::Prop);
                let id = ModelId::random().map_err(words)?;
                Document::new(ModelInfo::new(id, kind, order.name.as_str()))
            }
        };
        make_room(&order.path)?;
        let mut project = Project::begin(document, "New", &self.folder).map_err(words)?;
        project.save(Some(&order.path), false).map_err(words)?;
        self.replace(project);
        self.overview()
    }

    pub(crate) fn take(&mut self, order: &OpenOrder) -> Told<Reply> {
        if let Some(name) = &order.outfit {
            return self.dress(&order.path, name);
        }
        self.may_leave(order.discard)?;
        if is_own(&order.path) {
            self.turn_to(&order.path)?;
            return self.overview();
        }
        let file = ModelFile::new(&order.path);
        let converted = FromFile::new(&file, rikka_model::registry())
            .convert()
            .map_err(words)?;
        let project =
            Project::begin(converted.document, "Taken over", &self.folder).map_err(words)?;
        self.replace(project);
        let note = "\nIt has no .rk3d file yet; save it with a `path`.";
        Ok(self
            .overview()?
            .appended(&format!("{}{note}", told(&converted.warnings))))
    }

    fn dress(&mut self, path: &Path, name: &str) -> Told<Reply> {
        let before = self.document()?;
        let mut document = (*before).clone();
        let added = FromFile::new(&ModelFile::new(path), rikka_model::registry())
            .add_outfit(&mut document, name)
            .map_err(words)?;
        let parts = document
            .outfits
            .get(&added.outfit)
            .map(|outfit| listed(outfit.parts.keys()))
            .unwrap_or_default();
        self.keep(name, document, &[&before])?;
        Ok(Reply::new(format!(
            "Added the outfit {} with {parts}.{}",
            added.outfit,
            told(&added.warnings)
        )))
    }

    pub(crate) fn save(&mut self, order: &SaveOrder) -> Told<Reply> {
        if order.path.as_deref().is_some_and(|path| !is_own(path)) {
            return Err(format!(
                "`path` has to end in .{EXTENSION}, the only format models are kept in"
            ));
        }
        let project = self.project_mut()?;
        let path = project
            .save(order.path.as_deref(), order.anyway)
            .map_err(words)?;
        self.stamp();
        self.show();
        Ok(Reply::new(format!("Saved to {}.", path.display())))
    }

    pub(crate) fn outfit(&self, asked: Option<&Key>) -> Told<Option<Key>> {
        let document = self.document()?;
        match asked {
            None => Ok(document.info.default_outfit.clone()),
            Some(key) if key.as_str() == "body" => Ok(None),
            Some(key) if document.outfits.contains_key(key) => Ok(Some(key.clone())),
            Some(key) => Err(format!(
                "there is no outfit \"{key}\"; there are body, {}",
                listed(document.outfits.keys())
            )),
        }
    }

    pub(crate) fn export(&mut self, order: &ExportOrder) -> Told<Reply> {
        let document: Arc<Document> = self.document()?;
        let extension = order.path.extension();
        if !extension.is_some_and(|extension| extension.eq_ignore_ascii_case(PICTURE)) {
            return Err(format!(
                "the picture of a material is written as .{PICTURE}"
            ));
        }
        let material = ElementRef::named(&order.material, &Owner::Body).map_err(words)?;
        let slot = order.slot.unwrap_or(TextureSlot::BaseColor);
        let template = template(&document, &material, slot)?;
        crate::template::write(&template, &order.path)?;
        Ok(Reply::new(format!(
            "Wrote the {slot:?} picture of {material} to {}, {} pixels square, with the UV map on a layer of its own that never reaches the model.",
            order.path.display(),
            template.size.width
        )))
    }
}

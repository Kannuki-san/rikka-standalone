use std::fmt::Write as _;
use std::sync::Arc;

use ade_model_edit::{Layer, layers};
use ade_model_figure::Bones;
use ade_model_tools::{Listing, ModelOrder};
use rikka_model::Bounds;
use rikka_rk3d::{
    Document, ElementRef, Key, Owner, PaintNode, Part, PartRef, Pose, Shaded, TextureSlot, Weave,
};
use rikka_tool::Reply;

use crate::activity::Activity;
use crate::describe_cloth::describe_cloth;
use crate::describe_rights::{describe_rights, seen_by_itself};
use crate::workshop::Desk;
use crate::{Told, listed, place, words};

const MOST_BONES: usize = 24;

fn size_of(part: &Part) -> String {
    let bounds = Bounds::from_points(part.mesh.positions.iter().copied());
    match bounds.is_empty() {
        true => "empty".to_owned(),
        false => format!("{} to {}", place(bounds.min), place(bounds.max)),
    }
}

fn line(place: &PartRef, part: &Part) -> String {
    let definition = &part.definition;
    format!(
        "- {place} ({}, layer {}, {} triangles, {})",
        definition.slot.id(),
        definition.layer,
        part.mesh.triangle_count(),
        size_of(part)
    )
}

fn outfits(document: &Document) -> String {
    let mut text = String::new();
    for (key, outfit) in &document.outfits {
        let definition = &outfit.definition;
        let is_default = document.info.default_outfit.as_ref() == Some(key);
        let _ = write!(text, "\n- {key} \"{}\"", definition.name);
        if is_default {
            text.push_str(" (default)");
        }
        if let Some(extends) = &definition.extends {
            let _ = write!(text, " extends {extends}");
        }
        if let Ok(resolved) = document.resolve(Some(key)) {
            let _ = write!(text, ": {}", listed(resolved.parts.keys()));
        }
        if definition.license.is_some() || !definition.authors.is_empty() {
            let owner = Owner::Outfit(key.clone());
            let rights = describe_rights(document.authors_of(&owner), document.license_of(&owner));
            let _ = write!(text, "\n  {rights}");
        }
    }
    text
}

fn materials(document: &Document) -> String {
    let mut text = String::new();
    for owner in document.owners() {
        let Some(held) = document.materials_of(&owner) else {
            continue;
        };
        for (key, material) in &held.materials {
            let name = ElementRef::owned(owner.clone(), key.clone());
            let style = match material.shading {
                Shaded::Toon(_) => "toon",
                Shaded::Pbr(_) => "pbr",
                Shaded::Unlit(_) => "unlit",
            };
            let _ = write!(
                text,
                "\n- {name} ({style}) on {}",
                listed(document.parts_showing(&name).map(|(place, _)| place))
            );
            for (slot, texture) in &material.textures {
                let _ = write!(text, "\n  {slot:?}: {}", texture.image);
            }
            if let Some(paint) = &material.paint {
                for slot in paint.outputs.keys() {
                    let stack = layers(paint, *slot);
                    let layers: Vec<String> = stack.iter().map(told).collect();
                    if *slot == TextureSlot::Shade
                        && paint.outputs.get(slot) == paint.outputs.get(&TextureSlot::BaseColor)
                    {
                        continue;
                    }
                    let _ = write!(
                        text,
                        "\n  painted {slot:?} at {} texels, from the bottom: {}",
                        paint.size,
                        listed(layers)
                    );
                    for layer in &stack {
                        text.push_str(&program(layer));
                    }
                }
            }
        }
        for (key, image) in &held.images {
            let _ = write!(
                text,
                "\n- image {}#{key} ({} KB)",
                owner.as_str(),
                image.bytes.len() / 1024
            );
        }
    }
    text
}

/// The code of a layer that is a program, to change it by.
fn program(layer: &Layer) -> String {
    let PaintNode::Shader { code, knobs, seed } = &layer.node else {
        return String::new();
    };
    let params = serde_json::json!(knobs);
    format!(
        "\n  {} is a program, params {params}, seed {seed}:\n```slang\n{}\n```",
        layer.key,
        code.trim_end()
    )
}

fn told(layer: &Layer) -> String {
    let mut text = layer.key.to_string();
    if !layer.name.is_empty() {
        let _ = write!(text, " \"{}\"", layer.name);
    }
    let _ = write!(text, " ({:?} {:.0} %", layer.mode, layer.opacity * 100.0);
    for (is_so, word) in [
        (layer.has_mask, ", masked"),
        (layer.follows(), ", stays on the surface"),
        (layer.hidden, ", hidden"),
    ] {
        if is_so {
            text.push_str(word);
        }
    }
    text.push(')');
    text
}

fn poses(document: &Document) -> String {
    let mut text = String::new();
    for (key, pose) in &document.poses {
        let check = if pose.check { "" } else { ", not checked" };
        let _ = write!(text, "\n- pose {key} \"{}\"{check}", pose.name);
    }
    for expression in &document.body.expressions {
        let binds = expression
            .morphs
            .iter()
            .map(|bind| format!("{} {}", bind.morph, bind.weight));
        let _ = write!(
            text,
            "\n- expression {} \"{}\": {}",
            expression.key,
            expression.name,
            listed(binds)
        );
    }
    text
}

fn bones(document: &Document) -> String {
    let bones = Bones::of(document);
    let mut text = String::new();
    for (name, spot) in bones.iter() {
        let human = spot.human.map(|human| format!(" = {}", human.name()));
        let parent = spot
            .parent
            .as_ref()
            .map(|parent| format!(" under {}", parent.key));
        let _ = write!(
            text,
            "\n- {name}{} at {}{}",
            human.unwrap_or_default(),
            place(spot.head()),
            parent.unwrap_or_default()
        );
    }
    let colliders = &document.body.skeleton.colliders;
    let _ = write!(
        text,
        "\nColliders: {}",
        listed(
            colliders
                .iter()
                .map(|held| format!("{} on {}", held.key, held.bone.key))
        )
    );
    text
}

fn detailed(name: &PartRef, part: &Part) -> String {
    let definition = &part.definition;
    let mesh = &part.mesh;
    let mut text = line(name, part);
    let _ = write!(
        text,
        "\n{} points, {} faces, \"{}\"",
        mesh.point_count(),
        mesh.face_count(),
        definition.name
    );
    if let Some(construction) = &part.construction {
        let modifiers = construction.modifiers.iter().map(|modifier| {
            let off = if modifier.enabled { "" } else { ", off" };
            let does = serde_json::to_string(&modifier.operation).unwrap_or_default();
            format!("{} {does}{off}", modifier.key)
        });
        let _ = write!(
            text,
            "\nEdited mesh: {} points, {} faces\nModifiers: {}",
            construction.cage.point_count(),
            construction.cage.face_count(),
            listed(modifiers)
        );
    }
    let regions = mesh
        .regions
        .iter()
        .map(|(key, region)| format!("{key} ({} faces)", region.faces.len()));
    let _ = write!(text, "\nRegions: {}", listed(regions));
    let slots = definition
        .materials
        .iter()
        .map(|slot| format!("{} shows {}", slot.key, slot.material));
    let _ = write!(text, "\nMaterials: {}", listed(slots));
    let _ = write!(
        text,
        "\nUV maps: {}",
        listed(mesh.uv_maps.iter().map(|map| &map.key))
    );
    let _ = write!(
        text,
        "\nMorphs: {}",
        listed(mesh.morphs.iter().map(|morph| &morph.key))
    );
    match (&mesh.weights, &definition.attach) {
        (Some(weights), _) => {
            let shown = weights.joints.iter().take(MOST_BONES);
            let _ = write!(text, "\nHangs on: {}", listed(shown));
            if let Some(more) = weights.joints.len().checked_sub(MOST_BONES + 1) {
                let _ = write!(text, " and {} more", more + 1);
            }
        }
        (None, Some(bone)) => {
            let _ = write!(text, "\nAttached to {bone}");
        }
        (None, None) => text.push_str("\nHangs on no bone"),
    }
    if !mesh.paths.is_empty() {
        let lines = mesh
            .paths
            .iter()
            .map(|(key, path)| format!("{key} ({} points)", path.points.len()));
        let _ = write!(text, "\nLines: {}", listed(lines));
    }
    if let Some(garment) = &definition.garment {
        text.push_str(&describe_cloth(garment));
    }
    if !definition.swings.is_empty() {
        let swings = definition.swings.iter().map(|swing| {
            let feel = &swing.feel;
            let values = [
                ("hertz", &feel.hertz),
                ("damping", &feel.damping),
                ("gravity", &feel.gravity),
                ("support", &feel.support),
                ("carried", &feel.carried),
                ("air", &feel.air),
                ("radius", &swing.radius),
            ];
            let values = values.map(|(name, value)| match value.keys.is_empty() {
                true => format!("{name} {:.3}", value.value),
                false => format!("{name} {:.3} to {:.3}", value.at(0.0), value.at(1.0)),
            });
            format!(
                "{} ({} strands of {} bones{}, {}, {}, {} colliders)",
                swing.key,
                swing.strands.len(),
                swing.strands.iter().map(Vec::len).max().unwrap_or(0),
                match swing.weave {
                    Weave::Loose => "",
                    Weave::Open => " woven open",
                    Weave::Loop => " woven into a loop",
                },
                values.join(", "),
                match &swing.limit {
                    Some(_) => "limited",
                    None => "no limit",
                },
                swing.colliders.len(),
            )
        });
        let _ = write!(text, "\nSwings: {}", listed(swings));
    }
    if let Some(seen) = seen_by_itself(definition.own_view) {
        let _ = write!(text, "\n{seen}");
    }
    if !definition.covers.hide.is_empty() {
        let _ = write!(text, "\nHides: {}", listed(&definition.covers.hide));
    }
    if !definition.overlaps.is_empty() {
        let overlaps = definition.overlaps.iter().map(|overlap| {
            format!(
                "{} {:?} {}",
                overlap.region, overlap.relation, overlap.against
            )
        });
        let _ = write!(text, "\nOverlaps: {}", listed(overlaps));
    }
    text
}

impl Desk {
    pub(crate) fn overview(&self) -> Told<Reply> {
        let project = self.project()?;
        let document = project.document();
        let info = &document.info;
        let file = match project.path() {
            Some(path) => path.display().to_string(),
            None => "no file yet".to_owned(),
        };
        let saved = if project.is_modified() {
            "unsaved changes"
        } else {
            "saved"
        };
        let mut text = format!(
            "\"{}\" ({:?}), {file}, {saved}.\nRights: {}\nParts:",
            info.name,
            info.kind,
            describe_rights(&info.authors, info.license.as_ref())
        );
        for (name, part) in document.parts() {
            let _ = write!(text, "\n{}", line(&name, part));
        }
        if document.parts().next().is_none() {
            text.push_str(" none");
        }
        let outfits = outfits(document);
        match outfits.is_empty() {
            true => text.push_str("\nOutfits: none; the body is shown."),
            false => {
                let _ = write!(text, "\nOutfits:{outfits}");
            }
        }
        for (key, reference) in project.references().iter() {
            let [width, height] = reference.size;
            let view = &reference.view;
            let _ = write!(
                text,
                "\nReference {key} \"{}\": {width}×{height} px, {:.2} m high around {}",
                reference.name,
                view.height,
                place(view.center)
            );
        }
        let entries = project.history();
        let current = project.current();
        if let (Some(last), Some(here)) = (
            entries.last(),
            entries.iter().find(|entry| entry.id == current),
        ) {
            let _ = write!(
                text,
                "\nHistory: entry {current} of {}, \"{}\".",
                last.id, here.name
            );
        }
        Ok(Reply::new(text))
    }

    pub(crate) fn describe(&self, order: &ModelOrder) -> Told<Reply> {
        let document = self.document()?;
        if let Some(name) = &order.part {
            let part = document.part(name).ok_or_else(|| {
                let known = listed(document.parts().map(|(place, _)| place));
                format!("there is no part {name}; the parts are {known}")
            })?;
            return Ok(Reply::new(detailed(name, part)));
        }
        let (title, text) = match order.list.unwrap_or(Listing::Overview) {
            Listing::Overview => return self.overview(),
            Listing::Bones => ("Bones", bones(&document)),
            Listing::Materials => ("Materials", materials(&document)),
            Listing::Poses => ("Poses and expressions", poses(&document)),
        };
        match text.is_empty() {
            true => Ok(Reply::new(format!("{title}: none"))),
            false => Ok(Reply::new(format!("{title}:{text}"))),
        }
    }

    pub(crate) fn check(&mut self, order: ade_model_tools::CheckOrder) -> Told<Reply> {
        let document = self.document()?;
        for (known, asked) in [
            (document.outfits.keys().collect::<Vec<_>>(), &order.outfits),
            (document.poses.keys().collect::<Vec<_>>(), &order.poses),
        ] {
            if let Some(missing) = asked.iter().flatten().find(|key| !known.contains(key)) {
                return Err(format!(
                    "there is no \"{missing}\"; there are {}",
                    listed(known)
                ));
            }
        }
        let is_whole = order.parts.is_none()
            && order.outfits.is_none()
            && order.poses.is_none()
            && !order.moving;
        let findings = match is_whole {
            true => self.findings()?,
            false => ade_model_check::check(
                &document,
                &ade_model_check::Asked {
                    parts: order.parts,
                    outfits: order.outfits,
                    poses: order.poses,
                    moving: order.moving,
                },
            )
            .into(),
        };
        self.tell(Activity::Finds(Arc::clone(&findings)));
        let poses = document.poses.values().filter(|pose| pose.check).count();
        if findings.is_empty() {
            return Ok(Reply::new(format!(
                "Nothing is wrong, at rest and in {poses} check poses."
            )));
        }
        let mut text = String::new();
        for level in [
            ade_model_check::Level::Error,
            ade_model_check::Level::Warning,
        ] {
            let of_level: Vec<String> = findings
                .iter()
                .filter(|finding| finding.level() == level)
                .map(|finding| format!("- {finding}"))
                .collect();
            if of_level.is_empty() {
                continue;
            }
            let title = match level {
                ade_model_check::Level::Error => "Wrong",
                ade_model_check::Level::Warning => "Worth a look",
            };
            let _ = writeln!(text, "{title}, {}:", of_level.len());
            text.push_str(&of_level[..of_level.len().min(40)].join("\n"));
            text.push('\n');
        }
        Ok(Reply::new(text.trim_end().to_owned()))
    }

    pub(crate) fn pose(&self, asked: Option<&Key>) -> Told<Option<Pose>> {
        let document = self.document()?;
        let known = |key| {
            document.poses.get(key).cloned().ok_or_else(|| {
                let known = listed(document.poses.keys());
                format!("there is no pose \"{key}\"; there are {known}")
            })
        };
        asked.map(known).transpose()
    }

    /// The model as it stands in a pose, wearing an outfit that shows all `needed` parts.
    pub(crate) fn posed(&self, pose: Option<&Key>, needed: &[&PartRef]) -> Told<Arc<Document>> {
        let document = self.document()?;
        let Some(pose) = self.pose(pose)? else {
            return Ok(document);
        };
        let own = needed.iter().find_map(|part| part.owner.outfit());
        let outfit = own.or(document.info.default_outfit.as_ref());
        let worn = document.resolve(outfit).map_err(words)?.parts;
        if let Some(missing) = needed.iter().find(|part| !worn.contains_key(part)) {
            let outfit = outfit.map_or("the bare body", Key::as_str);
            return Err(format!(
                "a pose moves only what is worn, and {outfit} does not wear {missing}"
            ));
        }
        let posed = ade_model_figure::posed(&document, outfit, &pose).map_err(words)?;
        Ok(Arc::new(posed))
    }
}

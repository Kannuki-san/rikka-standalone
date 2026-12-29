use ade_picture_tools::{LayerLook, LayerRef, LayerStep, LayerTransform, Leaving, Moving};
use rikka_image_edit::{Recipe, Reposition};
use rikka_paint_document::{Edit, Layer, LayerId, Placement, Properties, SelectionAction};
use rikka_types::Color;

use super::{Composer, Refusal, layers, refused};

const FROM_BACKGROUND: &str = "Layer 0";

impl Composer<'_> {
    pub(super) fn arrange(&mut self, step: LayerStep) -> Result<(), Refusal> {
        self.settle()?;
        let edit = match step {
            LayerStep::Place { above, image } => {
                let above = self.layer(above.as_ref())?.id;
                self.restack(&Edit::PlaceImage { above, image })?;
                return match self.target {
                    Some(placed) => self.note_extent(placed),
                    None => Ok(()),
                };
            }
            LayerStep::Transform { layer, transform } => {
                return self.transform(layer.as_ref(), &transform);
            }
            LayerStep::Restyle { layer, look } => {
                let restyled = restyled(&self.layer(layer.as_ref())?, look);
                return self.apply(&restyled);
            }
            LayerStep::New { name, above } => Edit::NewLayer {
                above: self.layer(above.as_ref())?.id,
                name,
            },
            LayerStep::Duplicate { layer, name } => {
                let layer = self.layer(layer.as_ref())?;
                Edit::DuplicateLayer {
                    layer: layer.id,
                    name: name.unwrap_or_else(|| format!("{} copy", layers::shown_name(&layer))),
                }
            }
            LayerStep::Delete { layer } => Edit::DeleteLayer {
                layer: self.layer(layer.as_ref())?.id,
            },
            LayerStep::Move { layer, to } => {
                let layer = self.layer(layer.as_ref())?.id;
                let to = match to {
                    Moving::Above(target) => Placement::Above(self.layer(Some(&target))?.id),
                    Moving::Below(target) => Placement::Below(self.layer(Some(&target))?.id),
                    Moving::Into(target) => Placement::Into(self.layer(Some(&target))?.id),
                    Moving::By(steps) => return self.shift(layer, steps),
                };
                Edit::MoveLayer { layer, to }
            }
            LayerStep::MergeDown { layer } => Edit::MergeDown {
                layer: self.layer(layer.as_ref())?.id,
            },
            LayerStep::MergeVisible => Edit::MergeVisible,
            LayerStep::Flatten => Edit::Flatten,
            LayerStep::Group { layers, name } => Edit::GroupLayers {
                layers: layers
                    .iter()
                    .map(|layer| Ok(self.layer(Some(layer))?.id))
                    .collect::<Result<Vec<LayerId>, Refusal>>()?,
                name,
            },
            LayerStep::Ungroup { layer } => Edit::Ungroup {
                layer: self.layer(layer.as_ref())?.id,
            },
            LayerStep::Clip { layer, clipped } => {
                let layer = self.layer(layer.as_ref())?.id;
                return self.apply(&Edit::SetClipped { layer, clipped });
            }
            LayerStep::Mask { layer, remove } => Edit::MaskLayer {
                layer: self.layer(layer.as_ref())?.id,
                region: (!remove).then(|| self.document.selection().clone()),
            },
            LayerStep::Lift {
                layer,
                name,
                leaving,
            } => return self.lift(layer.as_ref(), name, leaving),
            LayerStep::FromBackground { name } => Edit::LayerFromBackground {
                name: name.unwrap_or_else(|| FROM_BACKGROUND.to_owned()),
            },
        };
        self.restack(&edit)
    }

    fn lift(
        &mut self,
        layer: Option<&LayerRef>,
        name: String,
        leaving: Leaving,
    ) -> Result<(), Refusal> {
        let layer = self.paintable(layer)?;
        let part = self.document.selection().clone();
        if part.is_empty() {
            return Err(refused("select the part first"));
        }
        self.restack(&Edit::DuplicateLayer { layer, name })?;
        let lifted = self.target.ok_or_else(|| refused("nothing was lifted"))?;
        let layers = self.document.layers();
        let left = siblings(&layers, lifted)
            .and_then(|siblings| {
                let at = siblings.iter().position(|sibling| sibling.id == lifted)?;
                siblings.get(at + 1)
            })
            .map(|sibling| sibling.id)
            .ok_or_else(|| refused("nothing is left below"))?;
        self.apply(&Edit::Select {
            region: part.inverted(self.area()),
            by: SelectionAction::Invert,
        })?;
        if !self.document.selection().is_empty() {
            self.apply(&Edit::Erase {
                layer: lifted,
                background: Color::TRANSPARENT,
            })?;
        }
        self.apply(&Edit::Select {
            region: part,
            by: SelectionAction::Invert,
        })?;
        match leaving {
            Leaving::Filled => self.apply(&Edit::Heal { layer: left })?,
            Leaving::Clear => self.apply(&Edit::Erase {
                layer: left,
                background: Color::TRANSPARENT,
            })?,
            Leaving::Same => {}
        }
        self.target = Some(lifted);
        self.note_extent(lifted)
    }

    fn transform(
        &mut self,
        layer: Option<&LayerRef>,
        transform: &LayerTransform,
    ) -> Result<(), Refusal> {
        let layer = self.paintable(layer)?;
        let Some(extent) = self.document.layer_extent(layer)? else {
            return Err(refused("the layer is empty"));
        };
        let moved =
            Reposition::new(transform.map(extent.center()).rows()).resampling(transform.resampling);
        self.apply(&Edit::Develop {
            layer,
            recipe: Recipe::new().then(moved),
        })?;
        self.note_extent(layer)
    }

    fn shift(&mut self, layer: LayerId, steps: i32) -> Result<(), Refusal> {
        let layers = self.document.layers();
        let siblings = siblings(&layers, layer).unwrap_or_default();
        let at = siblings
            .iter()
            .position(|sibling| sibling.id == layer)
            .unwrap_or_default();
        let room = match steps > 0 {
            true => at,
            false => siblings.len().saturating_sub(at + 1),
        };
        let reach = steps.unsigned_abs() as usize;
        if reach > room {
            let way = if steps > 0 { "up" } else { "down" };
            return Err(Refusal(format!(
                "the layer can move at most {room} {way} among its siblings"
            )));
        }
        let to = match steps > 0 {
            true => Placement::Above(siblings[at - reach].id),
            false => Placement::Below(siblings[at + reach].id),
        };
        self.restack(&Edit::MoveLayer { layer, to })
    }
}

fn siblings(layers: &[Layer], id: LayerId) -> Option<&[Layer]> {
    match layers.iter().any(|layer| layer.id == id) {
        true => Some(layers),
        false => layers
            .iter()
            .find_map(|layer| siblings(&layer.children, id)),
    }
}

fn restyled(layer: &Layer, look: LayerLook) -> Edit {
    let id = layer.id;
    match look {
        LayerLook {
            name: Some(name),
            visible: None,
            opacity: None,
            blend: None,
        } => Edit::RenameLayer { layer: id, name },
        LayerLook {
            name: None,
            visible: Some(visible),
            opacity: None,
            blend: None,
        } => Edit::Show { layer: id, visible },
        LayerLook {
            name: None,
            visible: None,
            opacity: Some(opacity),
            blend: None,
        } => Edit::SetOpacity { layer: id, opacity },
        LayerLook {
            name: None,
            visible: None,
            opacity: None,
            blend: Some(blend),
        } => Edit::SetBlend { layer: id, blend },
        LayerLook {
            name,
            visible,
            opacity,
            blend,
        } => Edit::SetProperties {
            layer: id,
            properties: Properties {
                name: name.unwrap_or_else(|| layer.name.clone()),
                visible: visible.unwrap_or(layer.visible),
                opacity: opacity.unwrap_or(layer.opacity),
                blend: blend.unwrap_or(layer.blend),
            },
        },
    }
}

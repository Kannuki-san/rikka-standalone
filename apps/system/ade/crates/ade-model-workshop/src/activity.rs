use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use ade_model_check::Finding;
use ade_model_tools::Order;
use ade_model_view::{Extent, Shot, Subject};
use rikka_model::Bounds;
use rikka_physics_trial::Act;
use rikka_rk3d::{Changes, Document, PartRef, Scope};

/// How the model stands.
#[derive(Clone, Debug)]
pub struct Shown {
    pub document: Arc<Document>,
    pub path: Option<PathBuf>,
    pub is_modified: bool,
    /// The files its images are painted in.
    pub painted: Vec<PathBuf>,
}

/// What the agent does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    Reading,
    Measuring(PartRef),
    Looking,
    Checking,
    Wearing,
    /// By the name the change will have.
    Editing(String),
    Hanging(String),
    Travelling,
    Beginning(String),
    Opening(PathBuf),
    Saving,
    Exporting(PathBuf),
}

/// Parts the agent turns to.
#[derive(Clone, Debug)]
pub struct Regard {
    pub parts: BTreeMap<PartRef, Extent>,
    /// The box around all of it at rest.
    pub bounds: Bounds,
}

/// What the agent has before its eyes.
#[derive(Clone, Debug)]
pub struct Look {
    pub subject: Subject,
    pub shots: Vec<Shot>,
    /// What the figure does meanwhile.
    pub act: Option<Act>,
}

/// Something that happens in the workshop, for whoever watches.
#[derive(Clone, Debug)]
pub enum Activity {
    Begins(Work),
    /// The model stands another way from now on, with what is different when that is known.
    Stands {
        shown: Shown,
        changed: Option<Regard>,
    },
    Regards(Regard),
    Looks(Box<Look>),
    Finds(Arc<[Finding]>),
    /// The file does not hold the shown version, for this reason.
    Unwritten(String),
    /// The order is carried out, or refused.
    Ends {
        is_refused: bool,
    },
}

impl Work {
    pub(crate) fn of(order: &Order) -> Work {
        match order {
            Order::Model(_) => Work::Reading,
            Order::Measure(order) => Work::Measuring(order.part.clone()),
            Order::View(_) => Work::Looking,
            Order::Wear(_) => Work::Wearing,
            Order::Check(_) => Work::Checking,
            Order::Edit(order) => Work::Editing(order.name.clone()),
            Order::Reference(order) => Work::Hanging(order.reference.to_string()),
            Order::History(_) => Work::Travelling,
            Order::New(order) => Work::Beginning(order.name.clone()),
            Order::Open(order) => Work::Opening(order.path.clone()),
            Order::Save(_) => Work::Saving,
            Order::Export(order) => Work::Exporting(order.path.clone()),
        }
    }
}

impl Regard {
    pub(crate) fn parts(
        document: &Document,
        parts: impl IntoIterator<Item = PartRef>,
    ) -> Option<Regard> {
        let whole = parts.into_iter().map(|place| (place, Extent::Whole));
        Regard::new(document, whole.collect())
    }

    pub(crate) fn changes(
        before: &Document,
        after: &Document,
        changes: &Changes,
    ) -> Option<Regard> {
        let new = after.parts().map(|(place, _)| place);
        let new = new.filter(|place| before.part(place).is_none());
        let mut parts: BTreeMap<PartRef, Extent> =
            new.map(|place| (place, Extent::Whole)).collect();
        for change in &changes.meshes {
            let Some(part) = after.part(&change.part) else {
                continue;
            };
            let moved = change.moved_points();
            let moved = moved
                .iter()
                .filter_map(|(id, _)| part.mesh.point_index(*id));
            let moved: BTreeSet<u32> = moved.map(|point| point as u32).collect();
            let extent = match moved.is_empty() {
                true => Extent::Whole,
                false => Extent::Points(moved),
            };
            parts.insert(change.part.clone(), extent);
        }
        if !parts.is_empty() {
            return Regard::new(after, parts);
        }
        let named = changes.documents.iter().filter_map(|held| held.part());
        let named = named.filter(|place| after.part(place).is_some());
        let painted = after.parts().filter(|(_, part)| {
            part.definition.materials.iter().any(|slot| {
                let textures = after.material(&slot.material).into_iter();
                let mut textures = textures.flat_map(|material| material.textures.values());
                textures.any(|texture| {
                    let shown = texture.image.resolved(&slot.material.scope);
                    let mut images = changes.images.iter();
                    images.any(|image| {
                        shown.key == image.image && shown.scope == Scope::Owner(image.owner.clone())
                    })
                })
            })
        });
        Regard::parts(after, named.chain(painted.map(|(place, _)| place)))
    }

    fn new(document: &Document, parts: BTreeMap<PartRef, Extent>) -> Option<Regard> {
        let meshes = parts.iter().filter_map(|(place, extent)| {
            let mesh = &document.part(place)?.mesh;
            Some((mesh, extent))
        });
        let places = meshes.flat_map(|(mesh, extent)| {
            let places = mesh.positions.iter().enumerate();
            places.filter_map(move |(point, at)| match extent {
                Extent::Points(points) if !points.contains(&(point as u32)) => None,
                Extent::Whole | Extent::Points(_) => Some(*at),
            })
        });
        let bounds = Bounds::from_points(places);
        (!bounds.is_empty()).then_some(Regard { parts, bounds })
    }
}

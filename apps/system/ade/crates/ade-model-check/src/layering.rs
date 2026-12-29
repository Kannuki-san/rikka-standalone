use ade_model_figure::{Surface, swinging, worn};
use glam::Vec3;
use rikka_mesh_check::{Shell, pressed, sunken};
use rikka_model_core::PartSlot;
use rikka_rk3d::{Document, Key, Overlap, Relation, Result, Selected, Selection};

use crate::PARALLEL;
use crate::finding::{Finding, Kind};

const REACH: f32 = 0.05;
const GRAZED: f32 = 0.01;
const FEW: usize = 8;
const NOTICED: f32 = 0.0005;
const MOST_PULL: f32 = 3.0;
const SHORTEST: f32 = 0.004;

/// Where one layer dips into the one below.
struct Sinking {
    depth: f32,
    points: usize,
    at: Vec3,
}

/// A worn surface, ready to be compared with others.
pub(crate) struct Layer {
    surface: Surface,
    shell: Option<Shell>,
    shown: Vec<bool>,
}

/// Every surface an outfit shows.
pub(crate) fn layers(document: &Document, outfit: Option<&Key>) -> Result<Vec<Layer>> {
    let surfaces = worn(document, outfit)?;
    let shells = PARALLEL.map(&surfaces, |surface| {
        Shell::new(&surface.positions, &surface.triangles)
    });
    let layers = surfaces.into_iter().zip(shells);
    Ok(layers
        .map(|(surface, shell)| Layer {
            shown: surface.shown_points(),
            surface,
            shell,
        })
        .collect())
}

fn names(selection: &Selection, surface: &Surface, home: &Surface) -> bool {
    match &selection.selected {
        Selected::Local => surface.place == home.place,
        Selected::Part(part) => *part == surface.place,
        Selected::Slot(slot) => *slot == surface.slot,
    }
}

/// How deep the two may cut into each other, or nothing when it does not matter.
fn allowed<'a>(
    mut overlaps: impl Iterator<Item = &'a Overlap>,
    outer: &Surface,
    inner: &Surface,
) -> Option<f32> {
    let about = overlaps.find(|overlap| {
        (names(&overlap.region, outer, outer) && names(&overlap.against, inner, outer))
            || (names(&overlap.region, inner, outer) && names(&overlap.against, outer, outer))
    });
    match about.map(|overlap| (overlap.relation, overlap.max_depth)) {
        Some((Relation::Ignore, _) | (Relation::Through, None)) => None,
        Some((Relation::Through | Relation::Touch, Some(depth))) => Some(depth),
        Some((Relation::Touch, None)) => Some(0.004),
        _ => Some(NOTICED),
    }
}

fn is_expected(outer: &Surface, inner: &Surface) -> bool {
    let is_head = |slot: PartSlot| matches!(slot, PartSlot::Face | PartSlot::Hair);
    let body = |slot: PartSlot| slot == PartSlot::Body || is_head(slot);
    (is_head(outer.slot) && body(inner.slot)) || (body(outer.slot) && body(inner.slot))
}

fn sinking(
    [outer_rest, inner_rest]: [&Layer; 2],
    [outer, inner]: [&Layer; 2],
    left_out: &[bool],
    depth: f32,
) -> Option<Sinking> {
    let (inner_shell, outer_shell) = (inner.shell.as_ref()?, outer.shell.as_ref()?);
    let rest_shell = inner_rest.shell.as_ref()?;
    let mut pressed = pressed(rest_shell, inner_shell, &outer_rest.surface.positions);
    for (pressed, left_out) in pressed.iter_mut().zip(left_out) {
        *pressed |= left_out;
    }
    let contact = sunken(
        inner_shell,
        outer_shell,
        -depth,
        REACH,
        &|point| outer.shown[point as usize] && !pressed[point as usize],
        &|point| inner.shown[point as usize],
    );
    let below = contact
        .sunken
        .iter()
        .map(|sunken| (sunken.depth, outer.surface.positions[sunken.point as usize]));
    let through = contact
        .pokes
        .iter()
        .filter(|poke| poke.depth > 0.0)
        .map(|poke| (poke.depth, inner.surface.positions[poke.point as usize]));
    let all: Vec<(f32, Vec3)> = below.chain(through).collect();
    let (worst, at) = all.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0))?;
    Some(Sinking {
        depth: worst + depth,
        points: all.len(),
        at,
    })
}

fn tears(rest: &Document, surface: &Surface) -> Option<Finding> {
    let mesh = &rest.part(&surface.place)?.mesh;
    let mut worst = (1.0f32, Vec3::ZERO);
    let mut count = 0;
    for triangle in &surface.triangles {
        for at in 0..3 {
            let (a, b) = (triangle[at] as usize, triangle[(at + 1) % 3] as usize);
            let before = mesh.positions[a].distance(mesh.positions[b]);
            if before < SHORTEST {
                continue;
            }
            let pull = surface.positions[a].distance(surface.positions[b]) / before;
            count += usize::from(pull > MOST_PULL);
            if pull > worst.0 {
                worst = (pull, surface.positions[a]);
            }
        }
    }
    (count > 0).then(|| Finding {
        at: Some(worst.1),
        amount: worst.0,
        ..Finding::new(
            Kind::Tears,
            &surface.place.to_string(),
            format!(
                "{count} edges stretch up to {:.1}×; smooth the weights there",
                worst.0
            ),
        )
    })
}

/// How the figure stands while its layers are compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stand<'a> {
    Rest,
    /// A pose without physics, in which swinging points tell nothing.
    Posed(&'a Key),
    /// A moment of an act with physics, in which only swinging points tell anything new.
    Moving(&'a str),
}

impl Stand<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Rest => "rest",
            Self::Posed(pose) => pose.as_str(),
            Self::Moving(act) => act,
        }
    }

    /// Tells that the figure could not be brought to stand so.
    pub(crate) fn refused(&self, reason: String) -> Finding {
        Finding {
            poses: vec![self.name().to_owned()],
            ..Finding::new(Kind::Contradiction, "pose", reason)
        }
    }
}

/// What is wrong between the layers of an outfit as it stands. `general` are the overlaps the
/// outfit itself expects.
pub(crate) fn contacts(
    document: &Document,
    resting: &[Layer],
    layers: &[Layer],
    general: &[Overlap],
    stand: Stand<'_>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (outer_layer, outer_rest) in layers.iter().zip(resting) {
        let outer = &outer_layer.surface;
        let part = document.part(&outer.place);
        let own = part.map_or(&[][..], |part| &part.definition.overlaps);
        let left_out: Vec<bool> = match (stand, part) {
            (Stand::Posed(_), Some(part)) => swinging(&outer.place, part),
            (Stand::Moving(_), Some(part)) => {
                let swings = swinging(&outer.place, part);
                swings.into_iter().map(|swings| !swings).collect()
            }
            _ => Vec::new(),
        };
        if !left_out.is_empty() && left_out.iter().all(|left_out| *left_out) {
            continue;
        }
        for (inner_layer, inner_rest) in layers.iter().zip(resting) {
            let inner = &inner_layer.surface;
            if inner.layer >= outer.layer || is_expected(outer, inner) {
                continue;
            }
            let Some(depth) = allowed(own.iter().chain(general), outer, inner) else {
                continue;
            };
            let sinking = sinking(
                [outer_rest, inner_rest],
                [outer_layer, inner_layer],
                &left_out,
                depth,
            );
            if let Some(sinking) = sinking {
                let is_slight = sinking.points <= FEW && sinking.depth <= GRAZED;
                let kind = match stand != Stand::Rest && is_slight {
                    true => Kind::Grazes,
                    false => Kind::Sinks,
                };
                findings.push(Finding {
                    at: Some(sinking.at),
                    amount: sinking.depth * 1000.0,
                    against: Some(inner.place.to_string()),
                    ..Finding::new(
                        kind,
                        &outer.place.to_string(),
                        format!(
                            "{:.1} mm into {} at {} points",
                            sinking.depth * 1000.0,
                            inner.place,
                            sinking.points
                        ),
                    )
                });
            }
        }
        findings.extend(tears(document, outer));
    }
    for finding in &mut findings {
        finding.poses.push(stand.name().to_owned());
    }
    findings
}

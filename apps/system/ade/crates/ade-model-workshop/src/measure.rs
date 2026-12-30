use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ade_model_edit::Chosen;
use ade_model_figure::sections;
use ade_model_tools::MeasureOrder;
use glam::Vec3;
use rikka_mesh_build::rims;
use rikka_mesh_check::Shell;
use rikka_model::Bounds;
use rikka_polymesh::Polymesh;
use rikka_rk3d::{Part, PartRef};
use rikka_tool::Reply;

use crate::activity::{Activity, Regard};
use crate::workshop::Desk;
use crate::{Told, listed, millimetres, place};

const MOST_POINTS: usize = 200;
const SECTIONS: usize = 8;
const MOST_PIECES: usize = 40;
const FAR: f32 = 0.5;
const AXES: [&str; 3] = ["x", "y", "z"];

#[derive(Default)]
struct Piece {
    faces: usize,
    slot: usize,
    points: BTreeSet<u32>,
}

fn pieces(part: &Part, poly: &Polymesh, chosen: &Chosen) -> String {
    let mesh = &part.mesh;
    let mut found: BTreeMap<u32, Piece> = BTreeMap::new();
    for (face, id) in poly.face_components().ids.into_iter().enumerate() {
        if !chosen.faces[face] {
            continue;
        }
        let piece = found.entry(id).or_default();
        piece.faces += 1;
        let slot = mesh.face_materials.get(face);
        piece.slot = slot.map_or(0, |slot| usize::from(*slot));
        piece.points.extend(poly.face_verts(face));
    }
    let mut pieces: Vec<Piece> = found.into_values().collect();
    pieces.sort_by_key(|piece| std::cmp::Reverse(piece.faces));
    let mut text = format!("\n{} pieces:", pieces.len());
    for Piece {
        faces,
        slot,
        points,
    } in pieces.iter().take(MOST_PIECES)
    {
        let spots = points.iter().map(|&point| mesh.positions[point as usize]);
        let bounds = Bounds::from_points(spots);
        let bone = mesh.weights.as_ref().and_then(|weights| {
            let mut pulls = vec![0.0f32; weights.joints.len()];
            for &point in points {
                for (joint, weight) in weights.row(point as usize) {
                    pulls[usize::from(joint)] += weight;
                }
            }
            let strongest = (0..pulls.len()).max_by(|&a, &b| pulls[a].total_cmp(&pulls[b]))?;
            Some(weights.joints[strongest].to_string())
        });
        let slots = &part.definition.materials;
        let _ = write!(
            text,
            "\n- {faces} faces from {} to {}, {}, on {}",
            place(bounds.min),
            place(bounds.max),
            slots
                .get(*slot)
                .map_or("no material", |slot| slot.key.as_str()),
            bone.as_deref().unwrap_or("no bone")
        );
    }
    if let Some(more) = pieces.len().checked_sub(MOST_PIECES + 1) {
        let _ = write!(text, "\n… and {} smaller ones", more + 1);
    }
    text
}

impl Desk {
    pub(crate) fn measure(&self, order: &MeasureOrder) -> Told<Reply> {
        let name = &order.part;
        let document = self.document()?;
        let needed: Vec<&PartRef> = std::iter::once(name).chain(&order.to).collect();
        if let Some(missing) = needed.iter().find(|part| document.part(part).is_none()) {
            let known = listed(document.parts().map(|(place, _)| place));
            return Err(format!("there is no part {missing}; the parts are {known}"));
        }
        if let Some(regard) = Regard::parts(&document, needed.iter().map(|part| (*part).clone())) {
            self.tell(Activity::Regards(regard));
        }
        let document = self.posed(order.pose.as_ref(), &needed)?;
        let part = document.part(name).ok_or("the part is gone")?;
        let mesh = &part.mesh;
        let chosen = ade_model_edit::chosen(&document, name, order.wanted.as_ref())?;
        let points: Vec<usize> = (0..mesh.point_count())
            .filter(|&point| chosen.points[point])
            .collect();
        let faces = chosen.faces.iter().filter(|chosen| **chosen).count();
        let at = |point: &usize| mesh.positions[*point];
        let bounds = Bounds::from_points(points.iter().map(at));
        if bounds.is_empty() {
            return Err("the part is empty".to_owned());
        }
        let (low, high) = (bounds.min, bounds.max);
        let middle = points.iter().map(at).sum::<Vec3>() / points.len() as f32;
        let size = high - low;
        let mut text = format!(
            "{name}: {} points, {faces} faces from {} to {}, {:.3} × {:.3} × {:.3} m, points average {}.",
            points.len(),
            place(low),
            place(high),
            size.x,
            size.y,
            size.z,
            place(middle)
        );
        if let Some(asked) = &order.sections {
            let axis = asked.axis;
            let spots = match &asked.at {
                Some(at) => at.clone(),
                None => {
                    let count = asked.count.unwrap_or(SECTIONS).clamp(1, 40);
                    (0..count)
                        .map(|cut| low[axis] + size[axis] * (cut as f32 + 0.5) / count as f32)
                        .collect()
                }
            };
            let all = mesh.triangles();
            let triangles: Vec<[u32; 3]> = all
                .points(mesh)
                .into_iter()
                .zip(&all.faces)
                .filter(|(_, face)| chosen.faces[**face as usize])
                .map(|(points, _)| points)
                .collect();
            for section in sections(&mesh.positions, &triangles, axis, &spots) {
                let _ = write!(text, "\n{} = {:.3}:", AXES[axis], section.at);
                if section.loops.is_empty() {
                    text.push_str(" nothing");
                }
                for ring in section.loops.iter().take(6) {
                    let ranges = (0..3).filter(|other| *other != axis).map(|other| {
                        format!(
                            "{} {:.3}…{:.3}",
                            AXES[other], ring.low[other], ring.high[other]
                        )
                    });
                    let open = if ring.closed { "" } else { ", open" };
                    let _ = write!(
                        text,
                        " [{}, {:.3} around{open}]",
                        listed(ranges),
                        ring.length
                    );
                }
            }
        }
        let poly = (order.rims || order.pieces).then(|| mesh.to_polymesh());
        if let Some(poly) = poly.as_ref().filter(|_| order.rims) {
            let rims = rims(poly);
            let _ = write!(text, "\n{} open rims:", rims.len());
            for rim in rims.iter().take(24) {
                let spots = || {
                    rim.points
                        .iter()
                        .map(|&point| poly.positions[point as usize])
                };
                let middle = spots().sum::<Vec3>() / rim.points.len() as f32;
                let size = Bounds::from_points(spots()).size();
                let length: f32 = rim
                    .edges()
                    .map(|edge| {
                        let [one, other] = edge.map(|point| poly.positions[point as usize]);
                        one.distance(other)
                    })
                    .sum();
                let _ = write!(
                    text,
                    "\n- {} points around {}, {:.3} × {:.3} × {:.3} m, {length:.3} m long",
                    rim.points.len(),
                    place(middle),
                    size.x,
                    size.y,
                    size.z
                );
            }
        }
        if let Some(poly) = poly.as_ref().filter(|_| order.pieces) {
            text.push_str(&pieces(part, poly, &chosen));
        }
        if let Some(other) = &order.to {
            let below = document.part(other).ok_or("the part is gone")?;
            let triangles = below.mesh.triangles().points(&below.mesh);
            let shell = Shell::new(&below.mesh.positions, &triangles)
                .ok_or_else(|| format!("{other} has no faces"))?;
            let gaps: Vec<(f32, Vec3)> = points
                .iter()
                .map(at)
                .filter_map(|at| Some((shell.touch(at, FAR)?.height, at)))
                .collect();
            let least = gaps.iter().min_by(|a, b| a.0.total_cmp(&b.0));
            let most = gaps.iter().max_by(|a, b| a.0.total_cmp(&b.0));
            match (least, most) {
                (Some(least), Some(most)) => {
                    let mean = gaps.iter().map(|gap| gap.0).sum::<f32>() / gaps.len() as f32;
                    let _ = write!(
                        text,
                        "\nAbove {other}: least {} at {}, most {} at {}, {} on average.",
                        millimetres(least.0),
                        place(least.1),
                        millimetres(most.0),
                        place(most.1),
                        millimetres(mean)
                    );
                }
                _ => {
                    let _ = write!(text, "\nNo part of it lies within {FAR} m of {other}.");
                }
            }
        }
        if order.points {
            for &point in points.iter().take(MOST_POINTS) {
                let _ = write!(
                    text,
                    "\n{} {}",
                    mesh.points[point],
                    place(mesh.positions[point])
                );
            }
            if points.len() > MOST_POINTS {
                let _ = write!(text, "\n… and {} more", points.len() - MOST_POINTS);
            }
        }
        Ok(Reply::new(text))
    }
}

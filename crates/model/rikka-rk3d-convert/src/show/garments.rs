use glam::{Mat4, Vec3};
use rikka_model_core::{
    Elastic, Fastener, FastenerKind, FastenerLink, Garment, GarmentPoint, Garments, HeldTo, Hold,
    NodeId, Opening,
};
use rikka_rk3d::{Closure, ClothPoint, ElementRef, HoldTo, Mesh, NaturalShape, PartRef, Scope};
use rikka_spatial::Polyline;
use rustc_hash::FxHashMap;

use super::Scene;
use super::mesh::{Surface, corner_vertices};

pub(super) struct Placed {
    place: PartRef,
    node: NodeId,
    first: u32,
    positions: Vec<Vec3>,
    source: Mesh,
    vertex_points: Vec<u32>,
    vertex_corners: Vec<(u32, usize)>,
    point_vertices: FxHashMap<u32, Vec<u32>>,
}

impl Placed {
    fn new(place: PartRef, surface: &Surface) -> Placed {
        let source = surface.source.clone();
        let vertex_corners = source
            .drawn_faces()
            .iter()
            .flat_map(|&face| source.face_corners(face as usize))
            .zip(corner_vertices(&surface.mesh.polygons))
            .map(|(corner, &vertex)| (vertex, corner))
            .collect();
        let mut point_vertices: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
        for (vertex, &point) in surface.vertex_points.iter().enumerate() {
            point_vertices.entry(point).or_default().push(vertex as u32);
        }
        Placed {
            place,
            node: NodeId(0),
            first: 0,
            positions: surface.mesh.vertices.positions.clone(),
            vertex_points: surface.vertex_points.clone(),
            source,
            vertex_corners,
            point_vertices,
        }
    }

    pub(super) fn at(self, node: NodeId, first: u32) -> Placed {
        Placed {
            node,
            first,
            ..self
        }
    }

    fn line(&self, path: &ElementRef) -> Vec<u32> {
        let points = self.source.paths.get(&path.key).map(|path| &path.points);
        points
            .into_iter()
            .flat_map(|points| points.iter())
            .filter_map(|&id| {
                let point = self.source.point_index(id)? as u32;
                self.point_vertices.get(&point)?.first().copied()
            })
            .collect()
    }

    fn region(&self, region: &ElementRef) -> Vec<u32> {
        let points = self.source.region_points(&region.key).into_iter();
        let mut vertices: Vec<u32> = points
            .filter_map(|point| self.point_vertices.get(&point))
            .flatten()
            .copied()
            .collect();
        vertices.sort_unstable();
        vertices
    }

    fn measured(&self, line: &[u32]) -> Polyline {
        Polyline::new(line.iter().map(|&vertex| self.positions[vertex as usize]))
    }
}

struct Sewing<'s> {
    placed: &'s [Placed],
    own: usize,
}

impl<'s> Sewing<'s> {
    fn own(&self) -> &'s Placed {
        &self.placed[self.own]
    }

    fn home_of(&self, element: &ElementRef) -> Option<(usize, &'s Placed)> {
        let scope = Scope::Part(self.own().place.clone());
        let Scope::Part(part) = element.resolved(&scope).scope else {
            return None;
        };
        let garment = self.placed.iter().position(|placed| placed.place == part)?;
        Some((garment, &self.placed[garment]))
    }

    fn line(&self, path: &ElementRef) -> Vec<GarmentPoint> {
        self.home_of(path)
            .map(|(garment, placed)| {
                let line = placed.line(path).into_iter();
                line.map(|vertex| GarmentPoint { garment, vertex })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn region(&self, region: &ElementRef) -> Vec<GarmentPoint> {
        self.home_of(region)
            .map(|(garment, placed)| {
                let vertices = placed.region(region).into_iter();
                vertices
                    .map(|vertex| GarmentPoint { garment, vertex })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn position(&self, point: GarmentPoint) -> Vec3 {
        self.placed[point.garment].positions[point.vertex as usize]
    }

    fn point(&self, point: &ClothPoint) -> Option<GarmentPoint> {
        let (garment, placed) = self.home_of(&point.path)?;
        let line = placed.line(&point.path);
        let at = placed.measured(&line).nearest_to_share(point.at)?;
        Some(GarmentPoint {
            garment,
            vertex: *line.get(at)?,
        })
    }

    fn link(
        &self,
        one: GarmentPoint,
        other: GarmentPoint,
        gap: Option<f32>,
        at: f32,
    ) -> Option<FastenerLink> {
        let (from, to) = match (one.garment == self.own, other.garment == self.own) {
            (true, _) => (one, other),
            (false, true) => (other, one),
            (false, false) => return None,
        };
        (from != to).then_some(FastenerLink {
            from: from.vertex,
            to,
            gap,
            at,
        })
    }

    fn joined(&self, one: &ClothPoint, other: &ClothPoint) -> Vec<FastenerLink> {
        let ends = self.point(one).zip(self.point(other));
        ends.and_then(|(one, other)| self.link(one, other, None, 0.5))
            .into_iter()
            .collect()
    }

    fn zipped(&self, edges: &[ElementRef; 2]) -> Vec<FastenerLink> {
        let measured = edges.each_ref().map(|edge| {
            let line = self.line(edge);
            let measured = Polyline::new(line.iter().map(|&point| self.position(point)));
            (line, measured)
        });
        let mut links = Vec::new();
        for (side, (line, own)) in measured.iter().enumerate() {
            let (across, other) = &measured[1 - side];
            for (&point, at) in line.iter().zip(own.shares()) {
                let facing = other.nearest_to_share(at).and_then(|at| across.get(at));
                links.extend(facing.and_then(|&facing| self.link(point, facing, None, at)));
            }
        }
        links
    }

    fn taped(&self, sides: &[ElementRef; 2]) -> Vec<FastenerLink> {
        let [one, other] = sides.each_ref().map(|side| self.region(side));
        one.into_iter()
            .filter_map(|point| {
                let at = self.position(point);
                let facing = other.iter().copied().min_by(|&a, &b| {
                    let apart = |point| self.position(point).distance_squared(at);
                    apart(a).total_cmp(&apart(b))
                })?;
                self.link(point, facing, None, 0.5)
            })
            .collect()
    }

    fn laced(&self, eyelets: &[[ClothPoint; 2]], gap: f32) -> Vec<FastenerLink> {
        let last = eyelets.len().saturating_sub(1).max(1) as f32;
        eyelets
            .iter()
            .enumerate()
            .filter_map(|(index, [one, other])| {
                let (one, other) = self.point(one).zip(self.point(other))?;
                self.link(one, other, Some(gap), index as f32 / last)
            })
            .collect()
    }

    fn tied(&self, ends: &[ElementRef; 2], knot: &ClothPoint) -> Vec<FastenerLink> {
        let Some(knot) = self.point(knot) else {
            return Vec::new();
        };
        let at = self.position(knot);
        let [one, other] = ends.each_ref().map(|end| {
            self.line(end).into_iter().min_by(|&a, &b| {
                let apart = |point| self.position(point).distance_squared(at);
                apart(a).total_cmp(&apart(b))
            })
        });
        [(one, other), (one, Some(knot)), (other, Some(knot))]
            .into_iter()
            .filter_map(|(one, other)| self.link(one?, other?, None, 0.5))
            .collect()
    }

    fn fastener(&self, held: &rikka_rk3d::Fastener, openings: &[rikka_rk3d::Opening]) -> Fastener {
        let (kind, links) = match &held.closure {
            Closure::Button { on, hole } => (FastenerKind::Button, self.joined(on, hole)),
            Closure::Snap {
                sides: [one, other],
            } => (FastenerKind::Snap, self.joined(one, other)),
            Closure::Hook { on, eye } => (FastenerKind::Hook, self.joined(on, eye)),
            Closure::Zipper { opening, sliders } => {
                let opening = openings.iter().find(|held| held.key == *opening);
                (
                    FastenerKind::Zipper(*sliders),
                    opening.map_or_else(Vec::new, |opening| self.zipped(&opening.edges)),
                )
            }
            Closure::Tape { sides } => (FastenerKind::Tape, self.taped(sides)),
            Closure::Buckle {
                strap,
                buckle,
                holes,
                hole,
            } => {
                let through = ClothPoint {
                    path: strap.clone(),
                    at: holes.get(*hole as usize).copied().unwrap_or(1.0),
                };
                (FastenerKind::Buckle, self.joined(&through, buckle))
            }
            Closure::Lacing { eyelets, gap } => (FastenerKind::Lacing, self.laced(eyelets, *gap)),
            Closure::Tie { ends, knot } => (FastenerKind::Tie, self.tied(ends, knot)),
        };
        Fastener {
            name: self.own().place.element(held.key.clone()).to_string(),
            title: held.name.clone(),
            kind,
            strength: held.strength,
            links,
            shown: held
                .shown
                .as_ref()
                .map(|region| self.own().region(region))
                .unwrap_or_default(),
        }
    }
}

impl Scene<'_> {
    pub(super) fn placed(&self, place: &PartRef, surface: &Surface) -> Option<Placed> {
        let part = self.document.part(place)?;
        let is_cloth = part.definition.garment.is_some();
        is_cloth.then(|| Placed::new(place.clone(), surface))
    }

    pub(super) fn add_garments(&mut self) {
        let placed = std::mem::take(&mut self.cloth);
        let mut garments = Garments::default();
        for (index, own) in placed.iter().enumerate() {
            let home = &own.place;
            let Some(part) = self.document.part(home) else {
                continue;
            };
            let Some(garment) = &part.definition.garment else {
                continue;
            };
            let sewing = Sewing {
                placed: &placed,
                own: index,
            };
            let mut fabrics = vec![garment.fabric];
            let mut fabric_of = Vec::new();
            for (region, fabric) in &garment.fabrics {
                let slot = fabrics.len() as u8;
                fabric_of.resize(own.vertex_points.len(), 0);
                fabrics.push(*fabric);
                for vertex in own.region(region) {
                    fabric_of[vertex as usize] = slot;
                }
            }
            let holds = garment
                .holds
                .iter()
                .map(|hold| Hold {
                    name: hold.key.to_string(),
                    to: match &hold.to {
                        HoldTo::Body => HeldTo::Body,
                        HoldTo::Part { part } => placed
                            .iter()
                            .position(|placed| placed.place == *part)
                            .map_or(HeldTo::Body, HeldTo::Garment),
                    },
                    how: hold.how,
                    vertices: own.region(&hold.region),
                })
                .collect();
            let elastics = garment
                .elastics
                .iter()
                .map(|elastic| {
                    let mut path = own.line(&elastic.path);
                    if elastic.round {
                        path.extend(path.first().copied());
                    }
                    Elastic {
                        name: elastic.key.to_string(),
                        path,
                        relaxed: elastic.relaxed,
                        tension: elastic.tension,
                    }
                })
                .collect();
            let fasteners: Vec<Fastener> = garment
                .fasteners
                .iter()
                .map(|held| sewing.fastener(held, &garment.openings))
                .collect();
            for fastener in &fasteners {
                if fastener.links.is_empty() {
                    self.lose(format!(
                        "fastener \"{}\" joins nothing that is worn",
                        fastener.name
                    ));
                }
            }
            let natural = self.natural(own, &garment.natural);
            garments.garments.push(Garment {
                name: home.to_string(),
                title: part.definition.name.clone(),
                node: own.node,
                first: own.first,
                count: own.vertex_points.len() as u32,
                fabrics,
                fabric_of,
                natural,
                holds,
                elastics,
                openings: garment
                    .openings
                    .iter()
                    .map(|opening| Opening {
                        name: opening.name.clone(),
                        edges: opening.edges.each_ref().map(|edge| own.line(edge)),
                    })
                    .collect(),
                fasteners,
            });
        }
        self.builder.extend_with(garments);
        self.points = placed
            .into_iter()
            .map(|placed| (placed.place, placed.vertex_points))
            .collect();
    }

    fn natural(&self, own: &Placed, natural: &NaturalShape) -> Vec<Vec3> {
        match natural {
            NaturalShape::Modelled => Vec::new(),
            NaturalShape::Posed { pose } => {
                let Some(pose) = self.document.poses.get(pose) else {
                    return Vec::new();
                };
                let Some(weights) = &own.source.weights else {
                    return Vec::new();
                };
                let scope = Scope::Part(own.place.clone());
                let moves = self.rig.moves(pose);
                let palette: Vec<Mat4> = weights
                    .joints
                    .iter()
                    .map(|joint| {
                        let bone = self.rig.index(&joint.resolved(&scope));
                        bone.map_or(Mat4::IDENTITY, |bone| moves[bone])
                    })
                    .collect();
                own.vertex_points
                    .iter()
                    .zip(&own.positions)
                    .map(|(&point, &position)| {
                        let (total, moved) = weights.row(point as usize).fold(
                            (0.0, Vec3::ZERO),
                            |(total, moved), (joint, weight)| {
                                let place = palette[joint as usize].transform_point3(position);
                                (total + weight, moved + place * weight)
                            },
                        );
                        match total > 0.0 {
                            true => moved / total,
                            false => position,
                        }
                    })
                    .collect()
            }
            NaturalShape::Pattern { uv_map, size } => {
                let Some(map) = own.source.uv_map(uv_map.as_str()) else {
                    return Vec::new();
                };
                let mut flat = vec![Vec3::ZERO; own.vertex_points.len()];
                for &(vertex, corner) in &own.vertex_corners {
                    flat[vertex as usize] = (map.values[corner] * *size).extend(0.0);
                }
                flat
            }
        }
    }
}

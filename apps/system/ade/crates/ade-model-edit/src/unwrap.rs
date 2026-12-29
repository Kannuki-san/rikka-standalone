use glam::{Vec2, Vec3};
use rikka_mesh_build::edge_loop;
use rikka_polymesh::Polymesh;
use rikka_rk3d::{Key, PartRef};
use rikka_uv_unwrap::{
    Chart, FOLD, Laying, Packing, Pins, Quality, charts, cut_between, cut_folds, even_out, lay_out,
    pack, relax, seam_through, stitch, straighten,
};
use serde::Deserialize;

use crate::Told;
use crate::bench::Bench;
use crate::mesh::nearest_edge;
use crate::step::Act;
use crate::value::words;
use crate::wheres::{Chosen, Where, nearest_point, region_mask};

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Unwrap {
    part: PartRef,
    uv: Option<Key>,
    #[serde(default = "steep")]
    angle: f32,
    charts: Option<Vec<Key>>,
    #[serde(default = "narrow")]
    margin: f32,
    #[serde(default)]
    seams_only: bool,
}

fn steep() -> f32 {
    FOLD
}

fn narrow() -> f32 {
    0.006
}

impl Act for Unwrap {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let uv = match &self.uv {
            Some(uv) => uv.to_string(),
            None => bench.uv_name(&self.part),
        };
        let mut note = String::new();
        bench.rework(&self.part, None, |mesh, _| {
            let mut cuts = mesh.uv_seams().map(<[bool]>::to_vec);
            let cuts = cuts.get_or_insert_with(|| vec![false; mesh.edge_count()]);
            let regions: Vec<Vec<bool>> = self
                .charts
                .iter()
                .flatten()
                .map(|region| {
                    region_mask(mesh, region)
                        .map(<[bool]>::to_vec)
                        .ok_or_else(|| format!("{} has no region \"{region}\"", self.part))
                })
                .collect::<Told<_>>()?;
            let angle = (!self.seams_only).then_some(self.angle);
            cut_folds(mesh, cuts, angle, |_| true);
            cut_between(mesh, cuts, |a, b| {
                regions.iter().any(|region| region[a] != region[b])
            });
            let faces: Vec<u32> = (0..mesh.face_count() as u32).collect();
            let laying = Laying {
                may_cut: !self.seams_only,
                packing: Packing {
                    margin: self.margin.clamp(0.0, 0.1),
                    turns: true,
                },
            };
            let mut uvs = match mesh.uv_map(&uv) {
                Some(values) => values.to_vec(),
                None => vec![Vec2::ZERO; mesh.corner_count()],
            };
            let charts = lay_out(mesh, &faces, cuts, &mut uvs, mesh.uv_pins(&uv), laying);
            note = lies(&self.part, mesh, charts.len(), &uvs);
            match mesh.uv_map_mut(&uv) {
                Some(values) => values.copy_from_slice(&uvs),
                None => mesh.add_uv_map(uv, uvs),
            }
            Ok(())
        })?;
        bench.note(note);
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Seam {
    part: PartRef,
    path: Option<Vec<Vec3>>,
    around: Option<Vec3>,
    along: Option<Vec3>,
    #[serde(rename = "where")]
    wanted: Option<Where>,
    #[serde(default)]
    clear: bool,
}

impl Act for Seam {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        bench.rework(&self.part, self.wanted.as_ref(), |mesh, chosen| {
            let line = Line {
                path: self.path.as_deref(),
                around: self.around,
                along: self.along,
            };
            let edges = line.edges(mesh)?;
            if edges.is_empty() && !self.clear {
                return Err("give `path` or `around`".to_owned());
            }
            let is_everything = edges.is_empty();
            let listed: Vec<[u32; 2]> = mesh.edges.clone();
            let seams = mesh.uv_seams_mut();
            for edge in edges {
                seams[edge as usize] = !self.clear;
            }
            if is_everything {
                for (seam, edge) in seams.iter_mut().zip(listed) {
                    *seam &= !edge.iter().all(|&point| chosen.points[point as usize]);
                }
            }
            Ok(())
        })
    }
}

const TOGETHER: f32 = 1e-5;

fn lies(part: &PartRef, mesh: &Polymesh, charts: usize, uvs: &[Vec2]) -> String {
    let faces: Vec<u32> = (0..mesh.face_count() as u32).collect();
    let quality = Quality::of(mesh, &faces, uvs);
    format!(
        "{part} lies in {charts} charts over {:.0} % of the square, stretched {:.2}×",
        quality.covered * 100.0,
        quality.stretch
    )
}

fn laid(mesh: &Polymesh, uvs: &[Vec2]) -> Vec<Chart> {
    let owners = mesh.corner_faces();
    let around = mesh.edge_corners();
    let seams = mesh.uv_seams();
    let after = |corner: u32| mesh.next_corner(owners[corner as usize] as usize, corner as usize);
    let meets = |a: usize, b: usize| uvs[a].distance(uvs[b]) <= TOGETHER;
    let cuts: Vec<bool> = (0..mesh.edge_count())
        .map(|edge| {
            seams.is_some_and(|seams| seams[edge])
                || match around.get(edge) {
                    &[a, b] => !meets(a as usize, after(b)) || !meets(after(a), b as usize),
                    _ => false,
                }
        })
        .collect();
    let faces: Vec<u32> = (0..mesh.face_count() as u32).collect();
    charts(mesh, &faces, &cuts)
}

fn tend(
    bench: &mut Bench,
    part: &PartRef,
    uv: Option<&Key>,
    wanted: Option<&Where>,
    change: impl FnOnce(&mut Polymesh, &str, &Chosen, &[Chart], &mut [Vec2]) -> Told<()>,
) -> Told<()> {
    let uv = uv.map_or_else(|| bench.uv_name(part), Key::to_string);
    let mut note = String::new();
    bench.rework(part, wanted, |mesh, chosen| {
        let laid_out = mesh.uv_map(&uv).map(<[Vec2]>::to_vec);
        let mut uvs = laid_out
            .ok_or_else(|| format!("{part} has no UV map \"{uv}\"; use uv.unwrap first"))?;
        let known = laid(mesh, &uvs);
        change(mesh, &uv, chosen, &known, &mut uvs)?;
        note = lies(part, mesh, laid(mesh, &uvs).len(), &uvs);
        if let Some(values) = mesh.uv_map_mut(&uv) {
            values.copy_from_slice(&uvs);
        }
        Ok(())
    })?;
    bench.note(note);
    Ok(())
}

fn touched<'a>(known: &'a [Chart], chosen: &Chosen) -> Vec<&'a Chart> {
    let is_chosen = |chart: &&Chart| chart.faces.iter().any(|&face| chosen.faces[face as usize]);
    known.iter().filter(is_chosen).collect()
}

fn thorough() -> u32 {
    50
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Relax {
    part: PartRef,
    uv: Option<Key>,
    #[serde(rename = "where")]
    wanted: Option<Where>,
    #[serde(default = "thorough")]
    rounds: u32,
}

impl Act for Relax {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let (uv, wanted) = (self.uv.as_ref(), self.wanted.as_ref());
        tend(
            bench,
            &self.part,
            uv,
            wanted,
            |mesh, uv, chosen, known, uvs| {
                let pinned = mesh.uv_pins(uv);
                let mut held = vec![false; mesh.corner_count()];
                for (face, is_chosen) in chosen.faces.iter().enumerate() {
                    for corner in mesh.face(face) {
                        held[corner] = !is_chosen || pinned.is_some_and(|pinned| pinned[corner]);
                    }
                }
                let before = uvs.to_vec();
                let pins = Pins {
                    held: &held,
                    uvs: &before,
                };
                let rounds = self.rounds.clamp(1, 500) as usize;
                for chart in touched(known, chosen) {
                    let places = relax(mesh, chart, pins, rounds).map_err(words)?;
                    chart.write(&places, uvs);
                }
                Ok(())
            },
        )
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Pack {
    part: PartRef,
    uv: Option<Key>,
    #[serde(default = "narrow")]
    margin: f32,
    #[serde(default = "yes")]
    even: bool,
    #[serde(default = "yes")]
    turns: bool,
}

impl Act for Pack {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        tend(
            bench,
            &self.part,
            self.uv.as_ref(),
            None,
            |mesh, _, _, known, uvs| {
                if self.even {
                    even_out(mesh, &known.iter().collect::<Vec<_>>(), uvs);
                }
                let mut places: Vec<Vec<Vec2>> =
                    known.iter().map(|chart| chart.read(uvs)).collect();
                let packing = Packing {
                    margin: self.margin.clamp(0.0, 0.1),
                    turns: self.turns,
                };
                pack(&mut places, packing);
                for (chart, places) in known.iter().zip(&places) {
                    chart.write(places, uvs);
                }
                Ok(())
            },
        )
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Straighten {
    part: PartRef,
    uv: Option<Key>,
    #[serde(rename = "where")]
    wanted: Option<Where>,
}

impl Act for Straighten {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let (uv, wanted) = (self.uv.as_ref(), self.wanted.as_ref());
        tend(
            bench,
            &self.part,
            uv,
            wanted,
            |mesh, _, chosen, known, uvs| {
                for chart in touched(known, chosen) {
                    straighten(mesh, chart, &chosen.faces, uvs).map_err(words)?;
                }
                Ok(())
            },
        )
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Stitch {
    part: PartRef,
    uv: Option<Key>,
    path: Option<Vec<Vec3>>,
    around: Option<Vec3>,
    along: Option<Vec3>,
}

impl Act for Stitch {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        tend(
            bench,
            &self.part,
            self.uv.as_ref(),
            None,
            |mesh, _, _, known, uvs| {
                let line = Line {
                    path: self.path.as_deref(),
                    around: self.around,
                    along: self.along,
                };
                let mut edges = line.edges(mesh)?;
                let around = mesh.edge_faces();
                edges.retain(|&edge| around.get(edge as usize).len() == 2);
                if edges.is_empty() {
                    return Err(
                        "give `path` or `around` along edges with a face on both sides".to_owned(),
                    );
                }
                stitch(mesh, known, &edges, uvs);
                let seams = mesh.uv_seams_mut();
                for edge in edges {
                    seams[edge as usize] = false;
                }
                Ok(())
            },
        )
    }
}

struct Line<'a> {
    path: Option<&'a [Vec3]>,
    around: Option<Vec3>,
    along: Option<Vec3>,
}

impl Line<'_> {
    fn edges(&self, mesh: &Polymesh) -> Told<Vec<u32>> {
        let mut edges = Vec::new();
        if let Some(path) = self.path {
            let points: Vec<u32> = path
                .iter()
                .filter_map(|&at| nearest_point(mesh, at, |_| true))
                .map(|point| point as u32)
                .collect();
            edges = seam_through(mesh, &points).ok_or("`path` leaps between separate pieces")?;
        }
        if let Some(around) = self.around {
            let edge = nearest_edge(mesh, around, self.along).ok_or("no edge lies there")?;
            edges.extend(edge_loop(mesh, edge));
        }
        Ok(edges)
    }
}

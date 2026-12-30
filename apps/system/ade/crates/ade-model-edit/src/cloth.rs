use std::collections::BTreeMap;

use glam::Vec3;
use rikka_model_core::FastenerKind;
use rikka_rk3d::{
    Closure, ClothPoint, Elastic, ElementRef, Fabric, Fastener, Garment, Hold, HoldTo, Holding,
    Key, NaturalShape, Opening, PartRef, Path, Sliders,
};
use rikka_spatial::{Polyline, PolylinePoint};
use serde::Deserialize;

use crate::Told;
use crate::bench::{Bench, listed};
use crate::line::{Line, rim_points};
use crate::mesh::faces_of;
use crate::slit::slit;
use crate::step::Act;
use crate::value::words;
use crate::wheres::Where;

const PEEL: f32 = 2.0;
const GAP: f32 = 1e-3;
const BAND_TENSION: f32 = 8.0;
const LACES: u32 = 6;
const MOST_LACES: u32 = 64;
const MOST_SHOWN: f32 = 0.2;

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum FabricAt {
    Named(String),
    Values(FabricValues),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct FabricValues {
    like: Option<String>,
    weight: Option<f32>,
    thickness: Option<f32>,
    stretch: Option<f32>,
    bend: Option<f32>,
    friction: Option<f32>,
    damping: Option<f32>,
}

fn known_fabric(name: &str) -> Told<Fabric> {
    Fabric::named(name).ok_or_else(|| {
        let known = Fabric::ALL.iter().map(|(name, _)| *name);
        format!("there is no fabric \"{name}\"; there are {}", listed(known))
    })
}

impl FabricAt {
    fn over(&self, before: Fabric) -> Told<Fabric> {
        let values = match self {
            FabricAt::Named(name) => return known_fabric(name),
            FabricAt::Values(values) => values,
        };
        let base = match &values.like {
            Some(like) => known_fabric(like)?,
            None => before,
        };
        Ok(Fabric {
            weight: values.weight.unwrap_or(base.weight),
            thickness: values.thickness.unwrap_or(base.thickness),
            stretch: values.stretch.unwrap_or(base.stretch),
            bend: values.bend.unwrap_or(base.bend),
            friction: values.friction.unwrap_or(base.friction),
            damping: values.damping.unwrap_or(base.damping),
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum NaturalAt {
    Modelled,
    #[serde(untagged)]
    Posed {
        pose: Key,
    },
    #[serde(untagged)]
    Pattern {
        uv: Key,
        size: f32,
    },
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetCloth {
    part: PartRef,
    fabric: Option<FabricAt>,
    fabrics: Option<BTreeMap<Key, FabricAt>>,
    natural: Option<NaturalAt>,
    #[serde(default)]
    off: bool,
}

impl Act for SetCloth {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let definition = bench.definition(&self.part)?;
        if self.off {
            definition.garment = None;
            return Ok(());
        }
        let swings = std::mem::take(&mut definition.swings).len();
        let garment = definition
            .garment
            .get_or_insert_with(|| Garment::new(Fabric::COTTON));
        if let Some(fabric) = &self.fabric {
            garment.fabric = fabric.over(garment.fabric)?;
        }
        for (region, fabric) in self.fabrics.iter().flatten() {
            let before = garment.fabrics.get(&ElementRef::local(region.clone()));
            let fabric = fabric.over(before.copied().unwrap_or(garment.fabric))?;
            garment
                .fabrics
                .insert(ElementRef::local(region.clone()), fabric);
        }
        if let Some(natural) = &self.natural {
            garment.natural = match natural {
                NaturalAt::Modelled => NaturalShape::Modelled,
                NaturalAt::Posed { pose } => NaturalShape::Posed { pose: pose.clone() },
                NaturalAt::Pattern { uv, size } => NaturalShape::Pattern {
                    uv_map: uv.clone(),
                    size: *size,
                },
            };
        }
        if swings > 0 {
            bench.note(format!(
                "{} moves as cloth now, so its {swings} swings are gone",
                self.part
            ));
        }
        Ok(())
    }
}

fn garment<'b>(bench: &'b mut Bench<'_>, part: &PartRef) -> Told<&'b mut Garment> {
    bench
        .definition(part)?
        .garment
        .as_mut()
        .ok_or_else(|| format!("{part} is no cloth yet; use cloth.set first"))
}

fn put<T>(held: &mut Vec<T>, made: T, key: impl Fn(&T) -> &Key) {
    match held.iter().position(|known| key(known) == key(&made)) {
        Some(at) => held[at] = made,
        None => held.push(made),
    }
}

fn mark_line(bench: &mut Bench, part: &PartRef, key: &Key, name: &str, points: &[u32]) -> Told<()> {
    let mesh = bench.part_mut(part)?.edited_mesh_mut();
    let points: Vec<u32> = points
        .iter()
        .map(|&point| mesh.points[point as usize])
        .collect();
    let path = Path {
        name: name.to_owned(),
        points: points.into(),
    };
    mesh.paths.insert(key.clone(), path);
    Ok(())
}

fn line_named(bench: &Bench, part: &PartRef, line: &ElementRef) -> Told<Vec<Vec3>> {
    let home = rikka_rk3d::Scope::Part(part.clone());
    let place = line.resolved(&home);
    let rikka_rk3d::Scope::Part(owner) = &place.scope else {
        return Err(format!("{line} is no line of a part"));
    };
    let mesh = bench.part(owner)?.edited_mesh();
    let path = mesh.paths.get(&place.key).ok_or_else(|| {
        let known = listed(mesh.paths.keys());
        format!("{owner} has no line {}; it has {known}", place.key)
    })?;
    let places = path.points.iter().filter_map(|&id| mesh.point_index(id));
    Ok(places.map(|point| mesh.positions[point]).collect())
}

fn near(line: &[Vec3], at: Vec3) -> Told<PolylinePoint> {
    let line = Polyline::new(line.iter().copied());
    line.closest(at)
        .ok_or_else(|| "the line needs two points".to_owned())
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct DrawLine {
    part: PartRef,
    line: Key,
    name: Option<String>,
    path: Option<Vec<Vec3>>,
    around: Option<Vec3>,
    along: Option<Vec3>,
    rim: Option<Vec3>,
}

impl Act for DrawLine {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let mesh = bench.poly(&self.part)?;
        let (points, closed) = match self.rim {
            Some(rim) => rim_points(&mesh, rim)?,
            None => Line {
                path: self.path.as_deref(),
                around: self.around,
                along: self.along,
            }
            .points(&mesh)?,
        };
        let places = points.iter().map(|&point| mesh.positions[point as usize]);
        let length = Polyline::new(places).length();
        let name = self.name.as_deref().unwrap_or(self.line.as_str());
        mark_line(bench, &self.part, &self.line, name, &points)?;
        bench.note(format!(
            "line {} has {} points and is {length:.3} m long{}",
            self.line,
            points.len(),
            if closed { ", all around" } else { "" }
        ));
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum How {
    #[default]
    Fixed,
    Cling,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetHold {
    part: PartRef,
    hold: Key,
    #[serde(rename = "where")]
    wanted: Option<Where>,
    to: Option<String>,
    how: Option<How>,
    pressure: Option<f32>,
    peel: Option<f32>,
}

impl SetHold {
    fn clinging(&self, before: Holding) -> Holding {
        let usual = match before {
            Holding::Clinging { .. } => before,
            Holding::Fixed => Holding::CLOSE,
        };
        let Holding::Clinging { pressure, peel } = usual else {
            return usual;
        };
        let peel = match (self.pressure, before) {
            (Some(pressure), Holding::Fixed) => pressure * PEEL,
            _ => peel,
        };
        Holding::Clinging {
            pressure: self.pressure.unwrap_or(pressure),
            peel: self.peel.unwrap_or(peel),
        }
    }
}

fn mark_faces(bench: &mut Bench, part: &PartRef, region: &Key, wanted: &Where) -> Told<()> {
    let mesh = bench.poly(part)?;
    let chosen = bench.chosen(part, &mesh, Some(wanted))?;
    let faces = faces_of(&chosen)?;
    let mesh = bench.part_mut(part)?.edited_mesh_mut();
    let faces: Vec<u32> = faces
        .into_iter()
        .map(|face| mesh.faces[face as usize])
        .collect();
    let region_of = rikka_rk3d::Region {
        name: region.to_string(),
        faces: faces.into(),
    };
    mesh.regions.insert(region.clone(), region_of);
    Ok(())
}

impl Act for SetHold {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let to = match self.to.as_deref() {
            None => None,
            Some("body") => Some(HoldTo::Body),
            Some(name) => {
                let part: PartRef = name.parse().map_err(words)?;
                bench.part(&part)?;
                Some(HoldTo::Part { part })
            }
        };
        let known = garment(bench, &self.part)?
            .holds
            .iter()
            .find(|hold| hold.key == self.hold)
            .cloned();
        let region = match (&self.wanted, &known) {
            (Some(wanted), _) => {
                let own = garment(bench, &self.part)?.clone();
                let mesh = bench.part(&self.part)?.edited_mesh();
                let region = own.region_of_hold(&self.hold, &self.part, mesh.regions.keys());
                mark_faces(bench, &self.part, &region, wanted)?;
                ElementRef::local(region)
            }
            (None, Some(known)) => known.region.clone(),
            (None, None) => return Err("give `where` it is held".to_owned()),
        };
        let before = known.unwrap_or_else(|| Hold {
            key: self.hold.clone(),
            region: region.clone(),
            to: HoldTo::Body,
            how: Holding::Fixed,
        });
        let is_clinging = matches!(before.how, Holding::Clinging { .. });
        let how = match (self.how, is_clinging) {
            (Some(How::Fixed), _) | (None, false) => Holding::Fixed,
            (Some(How::Cling), _) | (None, true) => self.clinging(before.how),
        };
        let hold = Hold {
            region,
            to: to.unwrap_or(before.to),
            how,
            key: before.key,
        };
        put(&mut garment(bench, &self.part)?.holds, hold, |hold| {
            &hold.key
        });
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetElastic {
    part: PartRef,
    elastic: Key,
    line: Option<Key>,
    round: Option<bool>,
    relaxed: Option<f32>,
    tension: Option<f32>,
}

impl Act for SetElastic {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let known = garment(bench, &self.part)?
            .elastics
            .iter()
            .find(|elastic| elastic.key == self.elastic)
            .cloned();
        let path = match (&self.line, &known) {
            (Some(line), _) => ElementRef::local(line.clone()),
            (None, Some(known)) => known.path.clone(),
            (None, None) => return Err("give the `line` it runs along".to_owned()),
        };
        let line = line_named(bench, &self.part, &path)?;
        let mesh = bench.poly(&self.part)?;
        let ends = line.first().zip(line.last());
        let meets = ends.is_some_and(|(&one, &other)| {
            let mut edges = mesh.edges.iter();
            line.len() > 2
                && edges.any(|edge| {
                    let [a, b] = edge.map(|point| mesh.positions[point as usize]);
                    (a == one && b == other) || (a == other && b == one)
                })
        });
        let round = self.round.or(known.as_ref().map(|known| known.round));
        let made = Elastic {
            key: self.elastic.clone(),
            path,
            round: round.unwrap_or(meets),
            relaxed: self
                .relaxed
                .or(known.as_ref().map(|known| known.relaxed))
                .unwrap_or(0.8),
            tension: self
                .tension
                .or(known.as_ref().map(|known| known.tension))
                .unwrap_or(BAND_TENSION),
        };
        put(&mut garment(bench, &self.part)?.elastics, made, |elastic| {
            &elastic.key
        });
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetOpening {
    part: PartRef,
    opening: Key,
    name: Option<String>,
    cut: Option<Vec<Vec3>>,
    gap: Option<f32>,
    lines: Option<[ElementRef; 2]>,
}

fn side_keys(opening: &Key) -> Told<[Key; 2]> {
    let named = |side: &str| Key::new(format!("{opening}-{side}")).map_err(words);
    Ok([named("over")?, named("under")?])
}

impl SetOpening {
    fn cut(&self, bench: &mut Bench, along: &[Vec3]) -> Told<[ElementRef; 2]> {
        let before = bench.poly(&self.part)?;
        let line = Line {
            path: Some(along),
            around: None,
            along: None,
        };
        let (points, _) = line.points(&before)?;
        let cut = slit(&before, &points, self.gap.unwrap_or(GAP))?;
        let over = cut.sides[0].iter();
        let length = Polyline::new(over.map(|&point| cut.mesh.positions[point as usize])).length();
        bench.put(&self.part, &before, cut.mesh)?;
        let keys = side_keys(&self.opening)?;
        for (key, side) in keys.iter().zip(&cut.sides) {
            mark_line(bench, &self.part, key, key.as_str(), side)?;
        }
        bench.note(format!(
            "cut {} open over {length:.3} m; its sides are the lines {} and {}",
            self.part, keys[0], keys[1]
        ));
        Ok(keys.map(ElementRef::local))
    }
}

impl Act for SetOpening {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        garment(bench, &self.part)?;
        let edges = match (&self.cut, &self.lines) {
            (Some(along), None) => self.cut(bench, along)?,
            (None, Some(lines)) => {
                for line in lines {
                    line_named(bench, &self.part, line)?;
                }
                lines.clone()
            }
            _ => return Err("give either `cut` or `lines`".to_owned()),
        };
        let made = Opening {
            key: self.opening.clone(),
            name: self
                .name
                .clone()
                .unwrap_or_else(|| self.opening.to_string()),
            edges,
        };
        put(&mut garment(bench, &self.part)?.openings, made, |opening| {
            &opening.key
        });
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
enum Spot {
    Share(f32),
    Place(Vec3),
}

fn known_kind(name: &str) -> Told<FastenerKind> {
    FastenerKind::named(name).ok_or_else(|| {
        let known = listed(FastenerKind::ALL.map(FastenerKind::name));
        format!("there is no kind of fastener \"{name}\"; there are {known}")
    })
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SetFastener {
    part: PartRef,
    fastener: Key,
    kind: Option<String>,
    name: Option<String>,
    opening: Option<Key>,
    lines: Option<[ElementRef; 2]>,
    at: Option<Spot>,
    sliders: Option<u32>,
    sides: Option<[Where; 2]>,
    holes: Option<Vec<f32>>,
    hole: Option<u32>,
    count: Option<u32>,
    gap: Option<f32>,
    strength: Option<f32>,
    shown: Option<Where>,
}

impl SetFastener {
    fn lines(&self, bench: &mut Bench) -> Told<[ElementRef; 2]> {
        if let Some(lines) = &self.lines {
            return Ok(lines.clone());
        }
        let opening = self
            .opening
            .as_ref()
            .ok_or("give the `opening` it closes, or two `lines`")?;
        let garment = garment(bench, &self.part)?;
        garment
            .opening(opening)
            .map(|opening| opening.edges.clone())
            .ok_or_else(|| {
                let known = listed(garment.openings.iter().map(|opening| &opening.key));
                format!("there is no opening {opening}; there are {known}")
            })
    }

    fn pair(&self, bench: &mut Bench) -> Told<[ClothPoint; 2]> {
        let lines = self.lines(bench)?;
        let at = self.at.ok_or("give `at`, a place or a share of the line")?;
        let mut points = Vec::new();
        for path in lines {
            let line = line_named(bench, &self.part, &path)?;
            let at = match at {
                Spot::Share(at) => at,
                Spot::Place(place) => near(&line, place)?.share,
            };
            points.push(ClothPoint { path, at });
        }
        points.try_into().map_err(|_| "two sides".to_owned())
    }

    fn closure(&self, bench: &mut Bench, kind: FastenerKind) -> Told<Closure> {
        Ok(match kind {
            FastenerKind::Button => {
                let [on, hole] = self.pair(bench)?;
                Closure::Button { on, hole }
            }
            FastenerKind::Snap => Closure::Snap {
                sides: self.pair(bench)?,
            },
            FastenerKind::Hook => {
                let [on, eye] = self.pair(bench)?;
                Closure::Hook { on, eye }
            }
            FastenerKind::Zipper(_) => {
                self.lines(bench)?;
                Closure::Zipper {
                    opening: self
                        .opening
                        .clone()
                        .ok_or("give the `opening` it runs along")?,
                    sliders: match self.sliders {
                        None | Some(1) => Sliders::One,
                        Some(2) => Sliders::Two,
                        Some(count) => {
                            return Err(format!("`sliders` is {count}; a zipper has 1 or 2"));
                        }
                    },
                }
            }
            FastenerKind::Tape => {
                let sides = self.sides.as_ref().ok_or("give both `sides`")?;
                let mut keys = Vec::new();
                for (side, name) in sides.iter().zip(["loops", "hooks"]) {
                    let key = Key::new(format!("{}-{name}", self.fastener)).map_err(words)?;
                    mark_faces(bench, &self.part, &key, side)?;
                    keys.push(ElementRef::local(key));
                }
                let sides = keys.try_into().map_err(|_| "two sides".to_owned())?;
                Closure::Tape { sides }
            }
            FastenerKind::Buckle => {
                let [strap, buckle] = self.lines(bench)?;
                let line = line_named(bench, &self.part, &buckle)?;
                let at = match self.at {
                    Some(Spot::Share(at)) => at,
                    Some(Spot::Place(place)) => near(&line, place)?.share,
                    None => 0.5,
                };
                Closure::Buckle {
                    strap,
                    buckle: ClothPoint { path: buckle, at },
                    holes: self.holes.clone().unwrap_or_else(|| vec![0.5]),
                    hole: self.hole.unwrap_or(0),
                }
            }
            FastenerKind::Lacing => {
                let [one, other] = self.lines(bench)?;
                let count = self.count.unwrap_or(LACES);
                if !(1..=MOST_LACES).contains(&count) {
                    return Err(format!("`count` is {count}; give 1 to {MOST_LACES} pairs"));
                }
                let eyelets = (0..count)
                    .map(|index| {
                        let at = (index as f32 + 0.5) / count as f32;
                        let point = |path: &ElementRef| ClothPoint {
                            path: path.clone(),
                            at,
                        };
                        [point(&one), point(&other)]
                    })
                    .collect();
                Closure::Lacing {
                    eyelets,
                    gap: self.gap.unwrap_or(0.0),
                }
            }
            FastenerKind::Tie => {
                let ends = self.lines(bench)?;
                let Some(Spot::Place(place)) = self.at else {
                    return Err("give `at`, the place of the knot".to_owned());
                };
                let first = near(&line_named(bench, &self.part, &ends[0])?, place)?;
                let second = near(&line_named(bench, &self.part, &ends[1])?, place)?;
                let (path, at) = match first.distance <= second.distance {
                    true => (ends[0].clone(), first.share),
                    false => (ends[1].clone(), second.share),
                };
                Closure::Tie {
                    ends,
                    knot: ClothPoint { path, at },
                }
            }
        })
    }
}

impl Act for SetFastener {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let known = garment(bench, &self.part)?
            .fastener(&self.fastener)
            .cloned();
        let closure = match (&self.kind, &known) {
            (Some(kind), _) => self.closure(bench, known_kind(kind)?)?,
            (None, Some(known)) => known.closure.clone(),
            (None, None) => return Err("give its `kind`".to_owned()),
        };
        let shown = match &self.shown {
            Some(shown) => {
                let key = Key::new(format!("{}-shown", self.fastener)).map_err(words)?;
                mark_faces(bench, &self.part, &key, shown)?;
                let mesh = bench.part(&self.part)?.edited_mesh();
                let count = mesh.regions[&key].faces.len();
                if count as f32 > MOST_SHOWN * mesh.face_count() as f32 {
                    return Err(format!(
                        "`shown` names {count} of {} faces; give only what the fastener looks like, such as its `piece` with its `material`",
                        mesh.face_count()
                    ));
                }
                Some(ElementRef::local(key))
            }
            None => known.as_ref().and_then(|known| known.shown.clone()),
        };
        let strength = match self.strength {
            Some(strength) => (strength > 0.0).then_some(strength),
            None => known.as_ref().and_then(|known| known.strength),
        };
        let name = self.name.clone().or(known.map(|known| known.name));
        let made = Fastener {
            key: self.fastener.clone(),
            name: name.unwrap_or_else(|| self.fastener.to_string()),
            shown,
            strength,
            closure,
        };
        put(
            &mut garment(bench, &self.part)?.fasteners,
            made,
            |fastener| &fastener.key,
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct RemoveCloth {
    part: PartRef,
    hold: Option<Key>,
    elastic: Option<Key>,
    opening: Option<Key>,
    fastener: Option<Key>,
    line: Option<Key>,
}

fn drop_named<T>(held: &mut Vec<T>, key: &Key, kind: &str, of: impl Fn(&T) -> &Key) -> Told<()> {
    let before = held.len();
    held.retain(|known| of(known) != key);
    match held.len() < before {
        true => Ok(()),
        false => Err(format!("there is no {kind} {key}")),
    }
}

impl Act for RemoveCloth {
    fn run(&self, bench: &mut Bench) -> Told<()> {
        let garment = garment(bench, &self.part)?;
        if let Some(key) = &self.hold {
            drop_named(&mut garment.holds, key, "hold", |hold| &hold.key)?;
        }
        if let Some(key) = &self.elastic {
            drop_named(&mut garment.elastics, key, "elastic", |held| &held.key)?;
        }
        if let Some(key) = &self.fastener {
            drop_named(&mut garment.fasteners, key, "fastener", |held| &held.key)?;
        }
        if let Some(key) = &self.opening {
            drop_named(&mut garment.openings, key, "opening", |held| &held.key)?;
            garment.fasteners.retain(|fastener| {
                !matches!(&fastener.closure, Closure::Zipper { opening, .. } if opening == key)
            });
        }
        if let Some(key) = &self.line {
            let mesh = bench.part_mut(&self.part)?.edited_mesh_mut();
            if mesh.paths.remove(key).is_none() {
                return Err(format!("there is no line {key}"));
            }
            for note in bench.document.drop_broken_references() {
                bench.note(format!("dropped {note}"));
            }
        }
        Ok(())
    }
}

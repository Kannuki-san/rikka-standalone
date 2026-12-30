use std::sync::Arc;

use crate::support::{Boxes, Sheet, positions, style};
use glam::Vec3;
use rikka_model_core::{FastenerKind, Sliders};
use rikka_physics_cloth::{Cloth, FigureId, Inputs, Strain};
use rikka_physics_tailor::{
    Body, Cling, Closing, ClothAsset, Curve, Edge, EdgeKind, Fastener, PieceKind, Style, Tie,
};

const COLUMNS: u32 = 9;
const ROWS: u32 = 12;
const SPACING: f32 = 0.02;
const CUT: u32 = 6;
const STEPS: u32 = 90;
const PARTICLE_AREA: f32 = SPACING * SPACING;

fn loose() -> Style {
    Style {
        max_distance: Curve::flat(f32::INFINITY),
        ..style()
    }
}

struct Curtain {
    sheet: Sheet,
    asset: Arc<ClothAsset>,
}

impl Curtain {
    fn cut(strength: Option<f32>) -> Curtain {
        let sheet = Sheet::new(COLUMNS, ROWS, SPACING, PieceKind::Sheet);
        let mut asset = (*sheet.asset).clone();
        let piece = &mut asset.pieces[0];
        let is_upper = |particle: u32| particle < CUT * COLUMNS;
        let is_whole = |ids: &[u32]| ids.iter().all(|&id| is_upper(id) == is_upper(ids[0]));
        piece.edges.retain(|edge| is_whole(&edge.ends));
        piece
            .bends
            .retain(|bend| is_whole(&[bend.hinge, bend.wings].concat()));
        piece.triangles.retain(|corners| is_whole(corners));
        piece.tethers.clear();
        piece.bindings.clear();
        for particle in &mut piece.particles {
            particle.parent = None;
        }
        piece.ties = (0..COLUMNS)
            .map(|column| Tie {
                ends: [(CUT - 1) * COLUMNS + column, CUT * COLUMNS + column],
                rest: SPACING,
                fastener: 0,
                at: column as f32 / (COLUMNS - 1) as f32,
            })
            .collect();
        asset.fasteners = vec![Fastener {
            name: "zip".into(),
            title: "Zip".into(),
            kind: FastenerKind::Zipper(Sliders::One),
            strength,
        }];
        Curtain {
            sheet,
            asset: Arc::new(asset),
        }
    }

    fn run(&self, closing: impl Fn(u32) -> Closing) -> (Vec<Vec3>, Strain) {
        let mut cloth = crate::support::cloth(Cloth::builder().floor(-1.0));
        let figure = cloth
            .add_styled_figure(self.asset.clone(), [loose()])
            .expect("a figure");
        let instance = self.sheet.instance();
        for frame in 0..STEPS {
            let inputs = Inputs::new()
                .figure(figure, &instance)
                .close(figure, closing(frame));
            step(&mut cloth, frame, &inputs);
        }
        let strain = cloth.read_fasteners(figure).expect("the strains")[0];
        (positions(&mut cloth, figure), strain)
    }

    fn fallen(&self, points: &[Vec3], column: u32) -> f32 {
        let at = (CUT * COLUMNS + column) as usize;
        self.sheet.rest()[at].y - points[at].y
    }
}

fn step(cloth: &mut Cloth, frame: u32, inputs: &Inputs) {
    let time = f64::from(frame) / f64::from(cloth.rate());
    cloth.advance(time, inputs).expect("a step");
}

#[test]
fn closed_fastener_carries_what_hangs_from_it() {
    let curtain = Curtain::cut(None);
    let (points, strain) = curtain.run(|_| Closing::closed(0));
    for column in 0..COLUMNS {
        let fallen = curtain.fallen(&points, column);
        assert!(fallen < 0.01, "column {column} sank {fallen} m");
    }
    let weight = 0.004 * 7.84 * f32::from(u16::try_from(ROWS - CUT).expect("few rows"));
    assert!(
        (0.5 * weight..2.0 * weight).contains(&strain.load),
        "a tie bears {} N of {weight} N",
        strain.load
    );
    assert_eq!(strain.torn, 0.0);
}

#[test]
fn undone_fastener_lets_go_and_closes_again() {
    let curtain = Curtain::cut(None);
    let (points, _) = curtain.run(|_| Closing::open(0));
    let fallen = curtain.fallen(&points, 4);
    assert!(fallen > 0.3, "the undone half fell only {fallen} m");
    let (points, _) = curtain.run(|frame| match frame {
        10..20 => Closing::open(0),
        _ => Closing::closed(0),
    });
    let fallen = curtain.fallen(&points, 4);
    assert!(fallen < 0.02, "the closed half still hangs {fallen} m low");
}

#[test]
fn half_open_zipper_holds_only_its_closed_half() {
    let curtain = Curtain::cut(None);
    let (points, _) = curtain.run(|_| Closing {
        fastener: 0,
        from: 0.0,
        to: 0.5,
    });
    let (closed, open) = (
        curtain.fallen(&points, 0),
        curtain.fallen(&points, COLUMNS - 1),
    );
    assert!(closed < 0.02, "the closed end sank {closed} m");
    assert!(open > 0.04, "the open end sank only {open} m");
}

#[test]
fn weak_fastener_tears_open_and_strong_one_does_not() {
    for (strength, tears) in [(0.02, true), (5.0, false)] {
        let curtain = Curtain::cut(Some(strength));
        let (points, strain) = curtain.run(|_| Closing::closed(0));
        let fallen = curtain.fallen(&points, 4);
        assert_eq!(
            fallen > 0.3 && strain.torn > 0.9,
            tears,
            "{strength} N: fell {fallen} m, torn {}",
            strain.torn
        );
    }
}

#[test]
fn elastic_draws_the_hem_together() {
    let sheet = Sheet::new(COLUMNS, ROWS, SPACING, PieceKind::Sheet);
    let hem = |column: u32| (ROWS - 1) * COLUMNS + column;
    let width =
        |points: &[Vec3]| points[hem(0) as usize].distance(points[hem(COLUMNS - 1) as usize]);
    let widths: Vec<f32> = [None, Some(8.0)]
        .into_iter()
        .map(|tension| {
            let mut asset = (*sheet.asset).clone();
            if let Some(tension) = tension {
                let rest = SPACING * 0.5;
                asset.pieces[0]
                    .edges
                    .extend((1..COLUMNS).map(|column| Edge {
                        stiffness: Some(tension / rest),
                        ..Edge::new([hem(column - 1), hem(column)], rest, EdgeKind::Elastic)
                    }));
            }
            let mut cloth = crate::support::cloth(Cloth::builder());
            let figure = cloth
                .add_styled_figure(Arc::new(asset), [loose()])
                .expect("a figure");
            let instance = sheet.instance();
            for frame in 0..STEPS {
                step(&mut cloth, frame, &Inputs::new().figure(figure, &instance));
            }
            width(&positions(&mut cloth, figure))
        })
        .collect();
    assert!(
        widths[1] < 0.8 * widths[0],
        "the elastic hem is {} m wide, the plain one {} m",
        widths[1],
        widths[0]
    );
}

fn on_a_wall(cling: Option<Cling>) -> (Cloth, FigureId, Sheet) {
    const HALF: f32 = 0.3;
    let sheet = Sheet::new(COLUMNS, ROWS, SPACING, PieceKind::Sheet);
    let wall = &Boxes::new(1, HALF).asset.body;
    let mut asset = (*sheet.asset).clone();
    asset.body = Body {
        vertices: wall
            .vertices
            .iter()
            .map(|vertex| {
                let mut vertex = *vertex;
                vertex.rest.z -= HALF + 0.004;
                vertex
            })
            .collect(),
        ..wall.clone()
    };
    let piece = &mut asset.pieces[0];
    piece.tethers.clear();
    for particle in &mut piece.particles {
        particle.pinned = false;
        particle.parent = None;
        particle.clearance = 0.004;
        particle.friction = Some(0.5);
        particle.cling = cling;
    }
    let mut cloth = crate::support::cloth(Cloth::builder());
    let figure = cloth
        .add_styled_figure(Arc::new(asset), [loose()])
        .expect("a figure");
    let instance = sheet.instance();
    for frame in 0..STEPS {
        step(&mut cloth, frame, &Inputs::new().figure(figure, &instance));
    }
    (cloth, figure, sheet)
}

#[test]
fn clinging_cloth_stays_on_a_wall_that_plain_cloth_slides_down() {
    let weight = 0.004 * 7.84 / PARTICLE_AREA;
    let cases = [
        (None, false),
        (
            Some(Cling {
                pressure: 6.0 * weight,
                peel: 12.0 * weight,
                area: PARTICLE_AREA,
            }),
            true,
        ),
    ];
    for (cling, stays) in cases {
        let (mut cloth, figure, sheet) = on_a_wall(cling);
        let points = positions(&mut cloth, figure);
        let fallen = sheet
            .rest()
            .iter()
            .zip(&points)
            .map(|(rest, now)| rest.y - now.y)
            .fold(0.0f32, f32::max);
        assert_eq!(fallen < 0.03, stays, "{cling:?} sank {fallen} m");
    }
}

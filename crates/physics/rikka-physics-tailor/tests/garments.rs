use glam::{Vec2, Vec3, Vec4};
use rikka_humanoid::Anatomy;
use rikka_model_core::{
    Elastic, Fabric, Fastener, FastenerKind, FastenerLink, Garment, GarmentPoint, Garments, HeldTo,
    Hold, Holding, Material, Mesh, MeshId, Model, ModelBuilder, Node, NodeId, Opening, Submesh,
    Vertices,
};
use rikka_physics_tailor::{
    BindTarget, Budget, ClothAsset, ClothSettings, EdgeKind, FastenerSettings, Piece, Quality,
    Role, Strength, VertexKey, altered, fastener_place,
};

use crate::support;

const SIDE: u32 = 21;
const SPACING: f32 = 0.02;
const GAP: f32 = 0.0005;
const MIDDLE: u32 = SIDE / 2;
const SLIT_ROWS: u32 = 12;
const PRESSURE: f32 = 100.0;

struct Slit {
    positions: Vec<Vec3>,
    indices: Vec<u32>,
    edges: [Vec<u32>; 2],
}

fn slit_sheet(depth: f32) -> Slit {
    let at = |row: u32, column: u32| row * SIDE + column;
    let half = MIDDLE as f32 * SPACING;
    let mut positions: Vec<Vec3> = (0..SIDE)
        .flat_map(|row| {
            (0..SIDE).map(move |column| {
                let across = column as f32 * SPACING - half;
                Vec3::new(across, 1.0 - row as f32 * SPACING, depth)
            })
        })
        .collect();
    let twin = |row: u32| SIDE * SIDE + row;
    for row in 0..SLIT_ROWS {
        positions.push(Vec3::new(GAP, 1.0 - row as f32 * SPACING, depth));
    }
    let right = |row: u32, column: u32| match column == MIDDLE && row < SLIT_ROWS {
        true => twin(row),
        false => at(row, column),
    };
    let mut indices = Vec::new();
    for row in 0..SIDE - 1 {
        for column in 0..SIDE - 1 {
            let corner = |down: u32, along: u32| match column < MIDDLE {
                true => at(row + down, column + along),
                false => right(row + down, column + along),
            };
            indices.extend([corner(0, 0), corner(1, 0), corner(0, 1)]);
            indices.extend([corner(0, 1), corner(1, 0), corner(1, 1)]);
        }
    }
    let end = at(SLIT_ROWS, MIDDLE);
    let left = (0..SLIT_ROWS).map(|row| at(row, MIDDLE)).chain([end]);
    let right = (0..SLIT_ROWS).map(twin).chain([end]);
    Slit {
        edges: [left.collect(), right.collect()],
        positions,
        indices,
    }
}

fn garment(name: &str, node: u32, count: usize) -> Garment {
    Garment {
        name: name.into(),
        title: name.into(),
        node: NodeId(node),
        first: 0,
        count: count as u32,
        fabrics: vec![Fabric::COTTON],
        fabric_of: Vec::new(),
        natural: Vec::new(),
        holds: Vec::new(),
        elastics: Vec::new(),
        openings: Vec::new(),
        fasteners: Vec::new(),
    }
}

fn model_of(sheets: Vec<Slit>, garments: Vec<Garment>) -> Model {
    let mut builder = ModelBuilder::new();
    for sheet in sheets {
        let count = sheet.positions.len();
        let material = builder.add_material(Material::new("cloth"));
        let mesh = builder.add_mesh(Mesh {
            vertices: Vertices {
                positions: sheet.positions,
                normals: vec![Vec3::Z; count],
                tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); count],
                uvs: vec![Vec2::ZERO; count],
                ..Vertices::default()
            },
            submeshes: vec![Submesh {
                name: "cloth".into(),
                first_index: 0,
                index_count: sheet.indices.len() as u32,
                material: Some(material),
                bounds: Default::default(),
            }],
            indices: sheet.indices,
            ..Mesh::new("cloth")
        });
        builder.add_node(Node::new("cloth").mesh(mesh));
    }
    builder.extend_with(Garments { garments });
    builder.finish().expect("a model")
}

fn build(model: &Model) -> ClothAsset {
    build_with(model, &ClothSettings::new())
}

fn build_with(model: &Model, cloth_settings: &ClothSettings) -> ClothAsset {
    ClothAsset::build(
        model,
        &Anatomy::recognize(model),
        cloth_settings,
        Budget::from(Quality::Medium),
    )
    .expect("a cloth asset")
}

fn button(edges: &[Vec<u32>; 2]) -> Fastener {
    Fastener {
        name: "cloth#button".into(),
        title: "Button".into(),
        kind: FastenerKind::Button,
        strength: Some(20.0),
        links: vec![FastenerLink {
            from: edges[0][0],
            to: GarmentPoint {
                garment: 0,
                vertex: edges[1][0],
            },
            gap: None,
            at: 0.5,
        }],
        shown: Vec::new(),
    }
}

fn is_beside_slit(at: Vec3) -> bool {
    at.y > 1.0 - (SLIT_ROWS as f32 - 1.0) * SPACING
}

fn crossing(piece: &Piece) -> usize {
    piece
        .edges
        .iter()
        .map(|edge| edge.ends.map(|end| piece.particles[end as usize].rest))
        .filter(|ends| ends.iter().all(|&end| is_beside_slit(end)))
        .filter(|[one, other]| (one.x - GAP * 0.5) * (other.x - GAP * 0.5) < 0.0)
        .count()
}

#[test]
fn sides_of_an_opening_stay_apart_however_close_they_lie() {
    let sheet = slit_sheet(0.0);
    let count = sheet.positions.len();
    let edges = sheet.edges.clone();
    let whole = model_of(vec![slit_sheet(0.0)], vec![garment("cloth", 0, count)]);
    assert!(
        crossing(&build(&whole).pieces[0]) > 0,
        "nothing to keep apart"
    );
    let open = model_of(
        vec![sheet],
        vec![Garment {
            openings: vec![Opening {
                name: "Front".into(),
                edges: edges.clone(),
            }],
            fasteners: vec![button(&edges)],
            ..garment("cloth", 0, count)
        }],
    );
    let asset = build(&open);
    let piece = &asset.pieces[0];
    assert_eq!(crossing(piece), 0, "the sides are sewn together");
    for binding in &piece.bindings {
        let at = open.meshes[0].vertices.positions[binding.vertex as usize];
        let BindTarget::Triangles(influences) = &binding.target else {
            panic!("a sheet binds to triangles");
        };
        if !is_beside_slit(at) {
            continue;
        }
        let is_right = binding.vertex >= SIDE * SIDE || at.x > GAP;
        for influence in influences.iter().filter(|influence| influence.weight > 0.0) {
            let corners = piece.triangles[influence.triangle as usize]
                .map(|corner| piece.particles[corner as usize].rest);
            let farthest = corners
                .into_iter()
                .filter(|&corner| is_beside_slit(corner))
                .map(|corner| if is_right { corner.x } else { GAP - corner.x })
                .fold(f32::MAX, f32::min);
            assert!(
                farthest >= -GAP,
                "vertex {} at {at} hangs on the other side: {corners:?}",
                binding.vertex
            );
        }
    }
    assert_eq!(piece.ties.len(), 1);
    assert_eq!(asset.fasteners.len(), 1);
    assert_eq!(asset.fasteners[0].strength, Some(20.0));
    let [one, other] = piece.ties[0]
        .ends
        .map(|end| piece.particles[end as usize].rest);
    assert!(
        (one.x < GAP) != (other.x < GAP),
        "the button joins one side"
    );
    assert!(piece.ties[0].rest < 0.05);
    assert!(piece.particles.iter().all(|particle| !particle.pinned));
    assert!(piece.tethers.is_empty());
}

#[test]
fn natural_shape_sets_the_lengths_of_the_cloth() {
    let sheet = slit_sheet(0.0);
    let count = sheet.positions.len();
    let shrink = Vec3::new(0.5, 1.0, 1.0);
    let natural = sheet.positions.iter().map(|at| *at * shrink).collect();
    let model = model_of(
        vec![sheet],
        vec![Garment {
            natural,
            ..garment("cloth", 0, count)
        }],
    );
    let asset = build(&model);
    let piece = &asset.pieces[0];
    for edge in &piece.edges {
        let [one, other] = edge.ends.map(|end| piece.particles[end as usize].rest);
        let wanted = ((one - other) * shrink).length();
        assert!(
            (edge.rest - wanted).abs() < 0.02 * wanted + 1.0e-4,
            "{} instead of {wanted}",
            edge.rest
        );
    }
}

#[test]
fn holds_and_elastics_reach_the_particles_they_name() {
    let sheet = slit_sheet(0.0);
    let count = sheet.positions.len();
    let row = |row: u32| (0..SIDE).map(move |column| row * SIDE + column);
    let hold = |name: &str, how, vertices: Vec<u32>| Hold {
        name: name.into(),
        to: HeldTo::Body,
        how,
        vertices,
    };
    let model = model_of(
        vec![sheet],
        vec![Garment {
            holds: vec![
                hold("collar", Holding::Fixed, (0..3).flat_map(row).collect()),
                hold(
                    "waist",
                    Holding::Clinging {
                        pressure: PRESSURE,
                        peel: 2.0 * PRESSURE,
                    },
                    (14..17).flat_map(row).collect(),
                ),
            ],
            elastics: vec![Elastic {
                name: "hem".into(),
                path: row(SIDE - 1).collect(),
                relaxed: 0.5,
                tension: 5.0,
            }],
            ..garment("cloth", 0, count)
        }],
    );
    let asset = build(&model);
    let piece = &asset.pieces[0];
    let band = |rows: std::ops::Range<f32>| {
        piece.particles.iter().filter(move |particle| {
            let row = (1.0 - particle.rest.y) / SPACING;
            rows.contains(&row)
        })
    };
    assert!(band(-0.5..1.0).all(|particle| particle.pinned));
    assert!(band(6.0..21.0).all(|particle| !particle.pinned));
    assert!(band(14.5..15.5).all(|particle| {
        particle
            .cling
            .is_some_and(|cling| cling.pressure == PRESSURE && cling.area > 0.0)
    }));
    assert!(band(6.0..11.0).all(|particle| particle.cling.is_none()));
    let elastic: Vec<_> = piece
        .edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Elastic)
        .collect();
    let natural: f32 = elastic.iter().map(|edge| edge.rest * 2.0).sum();
    let hem = (SIDE - 1) as f32 * SPACING;
    assert!(
        (natural - hem).abs() < 0.15 * hem,
        "the band is {natural} m of {hem} m long"
    );
}

fn strapped_coat() -> ClothAsset {
    let (coat, strap) = (slit_sheet(0.0), slit_sheet(0.01));
    let (coat_count, strap_count) = (coat.positions.len(), strap.positions.len());
    let model = model_of(
        vec![coat, strap],
        vec![
            garment("coat", 0, coat_count),
            Garment {
                holds: vec![Hold {
                    name: "shoulder".into(),
                    to: HeldTo::Garment(0),
                    how: Holding::Fixed,
                    vertices: (0..2 * SIDE).collect(),
                }],
                ..garment("strap", 1, strap_count)
            },
        ],
    );
    build(&model)
}

#[test]
fn hand_on_a_garment_takes_nothing_of_the_one_it_lies_on() {
    let asset = strapped_coat();
    let particles = &asset.pieces[0].particles;
    let coat = particles.iter().find(|held| held.garment == Some(0));
    let at = coat.expect("the coat").rest;
    for garment in [0, 1] {
        let pick = asset.pick_garment(garment, at, 3.0 * SPACING);
        let members = pick.expect("cloth in reach").members;
        assert!(members.len() > 1);
        let mut owners = members
            .iter()
            .map(|member| particles[member.particle].garment);
        assert!(owners.all(|owner| owner == Some(garment)));
    }
}

#[test]
fn trim_sewn_to_a_garment_moves_with_it_in_one_piece() {
    let asset = strapped_coat();
    assert_eq!(asset.pieces.len(), 1);
    let piece = &asset.pieces[0];
    let is_strap = |end: u32| piece.particles[end as usize].rest.z > 0.005;
    let sewn: Vec<f32> = piece
        .edges
        .iter()
        .filter(|edge| is_strap(edge.ends[0]) != is_strap(edge.ends[1]))
        .map(|edge| {
            let rests = edge.ends.map(|end| piece.particles[end as usize].rest.y);
            rests[0].min(rests[1])
        })
        .collect();
    assert!(!sewn.is_empty(), "nothing sews the strap on");
    assert!(
        sewn.iter().all(|&low| low > 1.0 - 6.0 * SPACING),
        "the strap is sewn on below its shoulder"
    );
}

#[test]
fn charm_on_a_strap_far_from_its_cloth_goes_with_the_strap() {
    let mut coat = slit_sheet(0.0);
    let first = coat.positions.len() as u32;
    let place = |index: u32| (index / 2, index % 2);
    let strap = (0..32)
        .map(place)
        .map(|(row, side)| Vec3::new(side as f32 * 0.02, 0.61 - row as f32 * 0.02, 0.001));
    coat.positions.extend(strap);
    for row in 0..15 {
        let at = first + row * 2;
        coat.indices
            .extend([at, at + 1, at + 2, at + 2, at + 1, at + 3]);
    }
    let charm = coat.positions.len() as u32;
    coat.positions.extend([
        Vec3::new(0.0, 0.3, 0.004),
        Vec3::new(0.02, 0.3, 0.004),
        Vec3::new(0.0, 0.28, 0.004),
    ]);
    coat.indices.extend([charm, charm + 1, charm + 2]);
    let count = coat.positions.len();
    let model = model_of(vec![coat], vec![garment("coat", 0, count)]);
    let asset = build(&model);
    let piece = &asset.pieces[0];
    let bound = piece
        .bindings
        .iter()
        .find(|binding| binding.vertex == charm)
        .expect("the charm is bound");
    let BindTarget::Triangles(influences) = &bound.target else {
        panic!("a sheet binds to triangles");
    };
    for influence in influences.iter().filter(|influence| influence.weight > 0.0) {
        for corner in piece.triangles[influence.triangle as usize] {
            let at = piece.particles[corner as usize].rest;
            assert!(at.y < 0.5, "the charm hangs on {at}");
        }
    }
}

#[test]
fn large_pieces_of_a_garment_that_meet_are_sewn_along_their_edge() {
    let mut dress = slit_sheet(0.0);
    let skirt = slit_sheet(0.004);
    let first = dress.positions.len() as u32;
    let drop = Vec3::Y * ((SIDE - 1) as f32 * SPACING + 0.008);
    dress
        .positions
        .extend(skirt.positions.iter().map(|at| *at - drop));
    dress
        .indices
        .extend(skirt.indices.iter().map(|index| index + first));
    let count = dress.positions.len();
    let model = model_of(vec![dress], vec![garment("dress", 0, count)]);
    let asset = build(&model);
    let piece = &asset.pieces[0];
    let waist = 1.0 - drop.y + 0.004;
    let half = MIDDLE as f32 * SPACING;
    let sewn: Vec<f32> = piece
        .edges
        .iter()
        .map(|edge| edge.ends.map(|end| piece.particles[end as usize].rest))
        .filter(|[one, other]| (one.y - waist) * (other.y - waist) < 0.0)
        .map(|[one, other]| {
            assert!(one.y.min(other.y) > waist - 0.1, "sewn far below the waist");
            one.x
        })
        .collect();
    let reaches = |x: f32| sewn.iter().any(|at| (at - x).abs() < 3.0 * SPACING);
    assert!(
        [-half, -half * 0.5, 0.0, half * 0.5, half]
            .into_iter()
            .all(reaches),
        "sewn at {sewn:?} only"
    );
}

#[test]
fn large_part_with_nobody_in_it_hangs_on_the_cloth_beside_it() {
    const BACK: f32 = -0.5;
    const BEHIND: f32 = 0.04;
    let mut coat = slit_sheet(0.0);
    for at in &mut coat.positions {
        at.z = BACK;
    }
    let first = coat.positions.len() as u32;
    let behind: Vec<Vec3> = coat
        .positions
        .iter()
        .map(|at| *at - Vec3::Z * BEHIND)
        .collect();
    let indices: Vec<u32> = coat.indices.iter().map(|index| index + first).collect();
    coat.positions.extend(behind);
    coat.indices.extend(indices);
    let count = coat.positions.len();
    let mut model = support::miku().clone();
    let worn = model_of(vec![coat], Vec::new());
    let mesh = MeshId(model.meshes.len() as u32);
    model.meshes.extend(worn.meshes);
    for submesh in &mut model.meshes[mesh.index()].submeshes {
        submesh.material = None;
    }
    let node = model.nodes.len() as u32;
    model.nodes.push(Node::new("coat").mesh(mesh));
    model.roots.push(NodeId(node));
    model.extensions.insert(Garments {
        garments: vec![garment("coat", node, count)],
    });
    let asset = build(&model);
    let depths = asset.pieces.iter().flat_map(|piece| {
        let depth = |end: u32| piece.particles[end as usize].rest.z;
        piece.edges.iter().map(move |edge| edge.ends.map(depth))
    });
    let sewn = depths
        .filter(|[one, other]| (one - other).abs() > BEHIND * 0.8)
        .count();
    assert!(sewn > 0, "the part behind hangs on nothing");
}

#[test]
fn settings_move_holds_and_fasteners() {
    let sheet = slit_sheet(0.0);
    let count = sheet.positions.len();
    let edges = sheet.edges.clone();
    let model = model_of(
        vec![sheet],
        vec![Garment {
            holds: vec![Hold {
                name: "collar".into(),
                to: HeldTo::Body,
                how: Holding::Fixed,
                vertices: (0..3 * SIDE).collect(),
            }],
            openings: vec![Opening {
                name: "Front".into(),
                edges: edges.clone(),
            }],
            fasteners: vec![button(&edges)],
            ..garment("cloth", 0, count)
        }],
    );
    let mut settings = ClothSettings::new();
    for vertex in 0..SIDE * SIDE {
        let role = match vertex / SIDE {
            0..3 => Role::Free,
            18.. => Role::Pinned,
            _ => continue,
        };
        settings.paint_role(VertexKey::new(NodeId(0), vertex), Some(role));
    }
    settings.set_fastener(
        "cloth#button",
        FastenerSettings {
            strength: Some(Strength::Endless),
            place: Some(0.5),
        },
    );
    let changed = altered(&model, &settings).expect("garments");
    let place = fastener_place(&model, &changed.garments[0], 0).expect("a place");
    assert!((place - 0.5).abs() < 0.06, "the button sits at {place}");
    let asset = build_with(&model, &settings);
    let piece = &asset.pieces[0];
    for particle in &piece.particles {
        let row = (1.0 - particle.rest.y) / SPACING;
        match row {
            row if row > 19.0 => assert!(particle.pinned, "row {row} is loose"),
            row if row < 16.0 => assert!(!particle.pinned, "row {row} is held"),
            _ => {}
        }
    }
    assert_eq!(asset.fasteners[0].strength, None);
    let tied = piece.particles[piece.ties[0].ends[0] as usize].rest;
    let middle = 1.0 - SLIT_ROWS as f32 * SPACING * 0.5;
    assert!((tied.y - middle).abs() < 2.0 * SPACING);
}

fn grid(across: Vec3, down: Vec3, from: Vec3, side: u32) -> Slit {
    let at = |row: u32, column: u32| row * side + column;
    let quads = (0..side - 1).flat_map(|row| (0..side - 1).map(move |column| (row, column)));
    Slit {
        positions: (0..side * side)
            .map(|index| from + down * (index / side) as f32 + across * (index % side) as f32)
            .collect(),
        indices: quads
            .flat_map(|(row, column)| {
                let [a, b] = [at(row, column), at(row, column + 1)];
                let [c, d] = [at(row + 1, column), at(row + 1, column + 1)];
                [a, c, b, b, c, d]
            })
            .collect(),
        edges: [Vec::new(), Vec::new()],
    }
}

fn parts_of(piece: &Piece) -> usize {
    let mut label: Vec<u32> = (0..piece.particles.len() as u32).collect();
    let mut is_settled = false;
    while !is_settled {
        is_settled = true;
        for ends in piece
            .edges
            .iter()
            .map(|edge| edge.ends.map(|end| end as usize))
        {
            let least = label[ends[0]].min(label[ends[1]]);
            for end in ends {
                is_settled &= label[end] == least;
                label[end] = least;
            }
        }
    }
    label.sort_unstable();
    label.dedup();
    label.len()
}

#[test]
fn a_flap_sewn_to_the_middle_of_a_cloth_stays_on_it() {
    let (across, down) = (Vec3::X * SPACING, Vec3::NEG_Y * SPACING);
    let mut cloth = grid(across, down, Vec3::Y, SIDE);
    let row = down * MIDDLE as f32;
    let out = (Vec3::Z + Vec3::NEG_Y * 0.5) * SPACING;
    let flap = grid(across, out, Vec3::Y + row, SIDE);
    let first = cloth.positions.len() as u32;
    cloth.positions.extend(&flap.positions);
    let shifted = flap.indices.iter().map(|corner| corner + first);
    cloth.indices.extend(shifted);
    let count = cloth.positions.len();
    let model = model_of(vec![cloth], vec![garment("cloth", 0, count)]);
    assert_eq!(parts_of(&build(&model).pieces[0]), 1);
}

#[test]
fn a_large_cloth_is_as_fine_as_the_budget_lets_it_be() {
    let (across, down) = (Vec3::X * 0.03, Vec3::NEG_Y * 0.03);
    let cloth = grid(across, down, Vec3::Y * 2.0, 41);
    let count = cloth.positions.len();
    let model = model_of(vec![cloth], vec![garment("cloth", 0, count)]);
    for quality in Quality::ALL {
        let budget = Budget::from(quality);
        let asset = ClothAsset::build(
            &model,
            &Anatomy::recognize(&model),
            &ClothSettings::new(),
            budget,
        )
        .expect("a cloth asset");
        let used = asset.pieces[0].particles.len() as f32 / budget.piece_particles as f32;
        assert!((0.6..=1.0).contains(&used), "{quality:?} uses {used} of it");
    }
}

#[test]
fn model_that_names_no_cloth_has_none() {
    let model = model_of(vec![slit_sheet(0.0)], Vec::new());
    assert!(build(&model).pieces.is_empty());
}

use std::sync::Arc;

use rikka_gpu::{Compute, Gpu};
use rikka_model_core::glam::Vec3;
use rikka_model_core::{Fabric, HumanBone, Import, Model, PartSlot, Registry};
use rikka_physics_dress::{Dressed, Error, Fit, Quality};
use rikka_physics_trial::{Act, Hands};
use rikka_polymesh::Polymesh;
use rikka_rk3d::{
    Closure, ClothPoint, Document, ElementRef, Fastener, Garment, Key, Lineage, Mesh, Opening,
    Outfit, OutfitDefinition, Owner, Part, PartDefinition, PartRef, Path,
};
use rikka_rk3d_convert::{FromModel, from_model, to_model};
use rikka_vrm::VrmImporter;

const AVATAR: &[u8] = include_bytes!("../../../model/rikka-vrm/assets/avatar.vrm");
const SETTLING: usize = 20;
const DRAWN: usize = 60;

fn compute() -> Compute {
    Gpu::builder()
        .app_name("rikka-physics-dress")
        .build()
        .expect("a Vulkan 1.4 device that can compute")
        .compute()
        .expect("compute")
}

fn avatar() -> Document {
    let registry = Arc::new(Registry::new().with_importer(VrmImporter));
    let model = Import::named_bytes("avatar.vrm", AVATAR.to_vec(), registry)
        .run()
        .expect("the avatar imports");
    from_model(&model, &FromModel::new("Avatar"))
        .expect("a document")
        .document
}

fn key(name: &str) -> Key {
    Key::new(name).expect("a key")
}

fn belted() -> Model {
    const AROUND: u32 = 36;
    const ROWS: u32 = 3;
    const HIGH: f32 = 0.04;
    const EASE: f32 = 0.004;
    let mut document = avatar();
    let bones = &document.body.skeleton.bones;
    let hips = bones
        .iter()
        .find(|bone| bone.human == Some(HumanBone::Hips))
        .expect("hips")
        .key
        .clone();
    let bare = to_model(&document, None).expect("the body shows");
    let anatomy = rikka_humanoid::Anatomy::recognize(&bare);
    let worlds = bare.world_transforms();
    let at = |bone| {
        let node = anatomy.node(bone).expect("a bone of the back");
        worlds[node.index()].w_axis.truncate()
    };
    let waist = at(HumanBone::Spine).lerp(at(HumanBone::Chest), 0.7);
    let skin = document
        .body
        .parts
        .values()
        .filter(|part| part.definition.slot == PartSlot::Body)
        .flat_map(|part| part.mesh.positions.iter())
        .filter(|at| (at.y - waist.y).abs() < HIGH * 0.5 && (at.x - waist.x).abs() < 0.2);
    let (low, high) = skin.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| {
        (low.min(*at), high.max(*at))
    });
    let (middle, half) = ((low + high) * 0.5, (high - low) * 0.5 + EASE);
    let positions = (0..=AROUND).flat_map(|column| {
        let turn = column as f32 / AROUND as f32 * std::f32::consts::TAU;
        (0..=ROWS).map(move |row| {
            let up = (row as f32 / ROWS as f32 - 0.5) * HIGH;
            Vec3::new(
                middle.x + half.x * turn.sin(),
                waist.y + up,
                middle.z + half.z * turn.cos(),
            )
        })
    });
    let at = |column: u32, row: u32| column * (ROWS + 1) + row;
    let faces = (0..AROUND).flat_map(|column| {
        (0..ROWS).map(move |row| {
            [
                at(column, row),
                at(column + 1, row),
                at(column + 1, row + 1),
                at(column, row + 1),
            ]
        })
    });
    let strap = Polymesh::from_polygons(positions.collect(), faces);
    let mut mesh = Mesh::from_polymesh(&strap, Lineage([5; 16]));
    let ends = [("over", 0), ("under", AROUND)];
    for (name, column) in ends {
        let points = (0..=ROWS).map(|row| mesh.points[at(column, row) as usize]);
        let path = Path {
            name: name.to_owned(),
            points: points.collect::<Vec<u32>>().into(),
        };
        mesh.paths.insert(key(name), path);
    }
    let mut garment = Garment::new(Fabric::DENIM);
    let edges = ends.map(|(name, _)| ElementRef::local(key(name)));
    garment.fasteners.push(Fastener {
        key: key("snap"),
        name: "Snap".to_owned(),
        shown: None,
        strength: None,
        closure: Closure::Snap {
            sides: edges.clone().map(|path| ClothPoint { path, at: 0.5 }),
        },
    });
    garment.openings.push(Opening {
        key: key("front"),
        name: "Front".to_owned(),
        edges,
    });
    let mut definition = PartDefinition::new("Belt", PartSlot::Accessories);
    definition.attach = Some(ElementRef::body(hips));
    definition.garment = Some(garment);
    let owner = key("belted");
    let mut outfit = Outfit {
        definition: OutfitDefinition::new("Belted"),
        ..Outfit::default()
    };
    let place = PartRef::new(Owner::Outfit(owner.clone()), key("belt"));
    outfit.definition.wear.insert(place);
    let part = Part::new(definition, mesh);
    outfit.parts.insert(key("belt"), Arc::new(part));
    document.outfits.insert(owner.clone(), outfit);
    to_model(&document, Some(&owner)).expect("the belt shows")
}

fn shown() -> Model {
    let document = avatar();
    let outfit = document.info.default_outfit.clone();
    to_model(&document, outfit.as_ref()).expect("the outfit shows")
}

fn steps(dressed: &mut Dressed, count: usize) {
    for _ in 0..count {
        dressed.step(&Hands::default()).expect("a step");
    }
}

#[test]
fn a_belt_comes_off_only_when_it_is_open() {
    const WORN: usize = 30;
    const PULLED: usize = 180;
    const BELT: &str = "belted/belt";
    let compute = compute();
    let model = Arc::new(belted());
    let drawn = |open: bool| -> Fit {
        let mut dressed =
            Dressed::new(&compute, Arc::clone(&model), Quality::Low).expect("a belt of cloth");
        dressed.begin(Act::Stand).expect("a stance");
        steps(&mut dressed, WORN);
        if open {
            dressed.fasten("belted/belt#snap", None).expect("a snap");
        }
        dressed.release(BELT).expect("a belt");
        dressed.draw(BELT, Vec3::NEG_Y * 0.6).expect("a hold");
        steps(&mut dressed, PULLED);
        dressed.let_go();
        steps(&mut dressed, WORN);
        let mut fits = dressed.fits().expect("the fits").into_iter();
        fits.find(|fit| fit.garment == BELT).expect("the belt")
    };
    let (closed, open) = (drawn(false), drawn(true));
    assert!(
        closed.ends[0].now.y > 0.8 && closed.stretch < 1.1,
        "a closed belt stays on the hips without giving way: {closed:?}"
    );
    assert!(
        open.ends[0].now.y < 0.3,
        "an open belt falls down: {open:?}"
    );
}

#[test]
fn clothes_stay_on_until_they_are_released() {
    let compute = compute();
    let model = Arc::new(shown());
    let mut dressed =
        Dressed::new(&compute, Arc::clone(&model), Quality::Low).expect("the avatar wears cloth");
    dressed.begin(Act::Stand).expect("a stance");
    steps(&mut dressed, SETTLING);
    let fits = dressed.fits().expect("the fits");
    assert_eq!(fits.len(), dressed.garments().len());
    let worn = fits
        .into_iter()
        .min_by(|one, other| one.ends[0].now.y.total_cmp(&other.ends[0].now.y))
        .expect("a garment");
    let garment = worn.garment.clone();
    assert!(worn.stretch < 1.2, "stretched to {}", worn.stretch);
    assert!(
        worn.hem_rise.abs() < 0.05,
        "the hem moved {}",
        worn.hem_rise
    );
    assert!(worn.slid < 0.05, "slid {} m", worn.slid);

    dressed.release(&garment).expect("a garment to release");
    dressed
        .draw(&garment, Vec3::Y * 0.6)
        .expect("a rim to hold");
    steps(&mut dressed, DRAWN);
    let fits = dressed.fits().expect("the fits");
    let drawn = fits
        .into_iter()
        .find(|fit| fit.garment == garment)
        .expect("the same garment");
    assert!(
        drawn.slid > worn.slid + 0.03 && drawn.hem_rise > worn.hem_rise + 0.1,
        "{garment} slid {} m and hangs {} m higher",
        drawn.slid,
        drawn.hem_rise - worn.hem_rise
    );

    assert!(matches!(
        dressed.release("nothing"),
        Err(Error::UnknownGarment(_))
    ));
    assert!(matches!(
        dressed.fasten("nothing", None),
        Err(Error::UnknownFastener(_))
    ));
}

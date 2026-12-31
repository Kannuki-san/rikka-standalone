use std::collections::{BTreeMap, BTreeSet};

use rikka_rk3d::{
    Alteration, CommercialUse, Document, Expression, ExpressionBind, Hidden, License, Notice,
    Permissions, Rights, TextureSlot, TextureUse, Wearers,
};

use crate::support::{element, key, part, sample, selection};

fn skinned(document: &mut Document, name: &str) {
    let held = document.part_mut(&part(name)).unwrap();
    held.definition.garment = None;
}

fn rights(document: &Document, outfit: Option<&str>) -> Rights {
    let outfit = outfit.map(key);
    document.rights(&document.resolve(outfit.as_ref()).unwrap())
}

fn allowed(rights: &Rights) -> Option<Permissions> {
    rights.license.as_ref()?.permissions
}

#[test]
fn only_what_everything_worn_allows_is_allowed() {
    let mut document = sample();
    let bare = rights(&document, None);
    assert_eq!(bare.authors, document.info.authors);
    assert_eq!(bare.license, document.info.license);
    assert_eq!(rights(&document, Some("uniform")), bare);

    let summer = rights(&document, Some("summer"));
    assert_eq!(summer.authors, ["Rikka", "夏屋"]);
    assert_eq!(
        summer.license.as_ref().unwrap().name,
        "CC BY 4.0 + CC BY-NC-ND 4.0"
    );
    let both = allowed(&summer).unwrap();
    assert_eq!(both.commercial, CommercialUse::Nobody);
    assert_eq!(both.changes, Alteration::Private);
    assert_eq!(both.worn_by, Wearers::Everyone);

    let found = document.outfits.get_mut(&key("summer")).unwrap();
    found.definition.license = Some(License::default());
    found.definition.authors.clear();
    let unknown = rights(&document, Some("summer"));
    assert_eq!(allowed(&unknown), None);
    assert_eq!(unknown.authors, ["Rikka"]);
    assert_eq!(unknown.license.unwrap().name, "CC BY 4.0 + unknown terms");
}

#[test]
fn borrowed_pictures_bring_their_rights() {
    let mut document = sample();
    let uniform = document.outfits.get_mut(&key("uniform")).unwrap();
    uniform.definition.authors = vec!["制服屋".to_owned()];
    uniform.definition.license = Some(License::named("CC BY-NC 4.0"));
    assert_eq!(rights(&document, None).authors, ["Rikka"]);

    let skin = document.material_mut(&element("body#skin")).unwrap();
    let print = TextureUse::new(element("uniform#cloth"));
    skin.textures.insert(TextureSlot::BaseColor, print);
    let printed = rights(&document, None);
    assert_eq!(printed.authors, ["Rikka", "制服屋"]);
    assert_eq!(allowed(&printed).unwrap().commercial, CommercialUse::Nobody);
}

#[test]
fn creative_commons_licenses_are_known_by_every_name() {
    let known = License::named("CC BY-SA 4.0");
    assert!(known.permissions.is_some());
    let address = known.url.clone().unwrap();
    for name in ["cc-by-sa-4.0", " CC BY SA 4.0 ", &address] {
        assert_eq!(License::named(name), known, "{name}");
    }
    let own = License::named("My own terms");
    assert_eq!((own.name.as_str(), own.permissions), ("My own terms", None));
}

#[test]
fn outfits_inherit_replace_and_remove() {
    let document = sample();
    let uniform = document.resolve(Some(&key("uniform"))).unwrap();
    let worn: Vec<String> = uniform.parts.keys().map(ToString::to_string).collect();
    assert_eq!(
        worn,
        [
            "body/torso",
            "uniform/shirt",
            "uniform/skirt",
            "uniform/tie"
        ]
    );
    assert!(uniform.parts[&part("uniform/tie")].optional);

    let summer = document.resolve(Some(&key("summer"))).unwrap();
    let worn: Vec<String> = summer.parts.keys().map(ToString::to_string).collect();
    assert_eq!(worn, ["body/torso", "summer/short-sleeve", "uniform/skirt"]);
    assert!(summer.notices.is_empty(), "{:?}", summer.notices);
    let skirt = &summer.parts[&part("uniform/skirt")];
    assert_eq!(skirt.materials[&key("fabric")], element("uniform#navy"));

    let bare = document.resolve(None).unwrap();
    assert_eq!(bare.parts.len(), 1);
}

#[test]
fn covering_ends_when_a_part_comes_off() {
    let mut document = sample();
    skinned(&mut document, "uniform/shirt");
    let uniform = document.outfits.get_mut(&key("uniform")).unwrap();
    uniform.definition.optional = BTreeSet::from([part("uniform/shirt"), part("uniform/tie")]);
    let torso = part("body/torso");
    let shrink = element("body/torso#shrink");

    let worn = document.resolve(Some(&key("uniform"))).unwrap();
    assert_eq!(
        worn.parts[&torso].hidden,
        Hidden::Regions(BTreeSet::from([key("chest")]))
    );
    assert_eq!(worn.morphs[&shrink], 1.0);
    let hidden = worn.parts[&torso]
        .hidden
        .faces(&document.part(&torso).unwrap().mesh);
    assert_eq!(hidden, [1, 2]);

    let taken = BTreeSet::from([part("uniform/shirt")]);
    let open = document
        .resolve_without(Some(&key("uniform")), &taken)
        .unwrap();
    assert_eq!(open.parts[&torso].hidden, Hidden::Nothing);
    assert_eq!(open.morphs[&shrink], 0.0);
    assert!(!open.is_complete());
    assert!(open.notices.contains(&Notice::MissingRequirement {
        part: part("uniform/tie"),
        required: part("uniform/shirt"),
    }));
}

#[test]
fn cloth_hides_nothing_but_still_shapes_what_it_covers() {
    let document = sample();
    let worn = document.resolve(Some(&key("uniform"))).unwrap();
    assert_eq!(worn.parts[&part("body/torso")].hidden, Hidden::Nothing);
    assert_eq!(worn.morphs[&element("body/torso#shrink")], 1.0);
}

#[test]
fn morphs_take_the_value_with_most_say() {
    let document = sample();
    let uniform = document.resolve(Some(&key("uniform"))).unwrap();
    assert_eq!(uniform.shapes[&key("bust")], 0.25);
    assert_eq!(uniform.morphs[&element("body/torso#smile")], 0.125);
    assert_eq!(uniform.morphs[&element("uniform/skirt#bust-large")], 0.25);
    assert_eq!(uniform.morphs[&element("uniform/skirt#short")], 0.0);

    let summer = document.resolve(Some(&key("summer"))).unwrap();
    assert_eq!(summer.morphs[&element("uniform/skirt#short")], 1.0);
    assert_eq!(summer.morphs[&element("uniform/skirt#bust-large")], 0.6);

    let grinning = document.expressed(&uniform, &BTreeMap::from([(key("grin"), 1.0)]));
    assert_eq!(grinning.morphs[&element("body/torso#smile")], 0.625);
    let beaming = document.expressed(&uniform, &BTreeMap::from([(key("happy"), 1.0)]));
    assert_eq!(beaming.morphs[&element("body/torso#smile")], 1.0);
}

#[test]
fn expressions_included_over_many_ways_add_up_at_once() {
    const LEVELS: usize = 40;
    let mut document = sample();
    let bind = |level: usize, side: &str| ExpressionBind {
        expression: key(&format!("{side}{level}")),
        weight: 0.5,
    };
    document.body.expressions = (0..LEVELS)
        .flat_map(|level| ["left", "right"].map(|side| (level, side)))
        .map(|(level, side)| Expression {
            expressions: match level + 1 < LEVELS {
                true => vec![bind(level + 1, "left"), bind(level + 1, "right")],
                false => Vec::new(),
            },
            ..Expression::new(key(&format!("{side}{level}")), side)
        })
        .collect();
    document.to_bytes().expect("expressions without a loop");

    let strengths = document.expanded(&BTreeMap::from([(key("left0"), 1.0)]));
    assert_eq!(strengths.get(&key("right0")), None);
    assert_eq!(strengths[&key("left1")], 0.5);
    assert_eq!(strengths[&key("right39")], 0.5);
}

#[test]
fn parent_edits_leave_the_child_savable() {
    let mut document = sample();
    let uniform = document.outfits.get_mut(&key("uniform")).unwrap();
    for gone in ["uniform/shirt", "uniform/skirt", "uniform/tie"] {
        uniform.definition.wear.remove(&part(gone));
    }
    uniform.definition.optional.clear();
    assert!(document.to_bytes().is_ok());
    let summer = document.resolve(Some(&key("summer"))).unwrap();
    assert!(summer.notices.contains(&Notice::NotWorn {
        outfit: key("summer"),
        part: part("uniform/shirt"),
    }));
    assert!(summer.notices.contains(&Notice::WithoutEffect {
        outfit: key("summer"),
        element: "uniform/skirt#short".to_owned(),
    }));
    assert!(!summer.parts.contains_key(&part("summer/short-sleeve")));
}

#[test]
fn covering_by_kind_finds_whatever_is_worn() {
    let mut document = sample();
    skinned(&mut document, "uniform/shirt");
    let shirt = document.part_mut(&part("uniform/shirt")).unwrap();
    shirt.definition.covers.hide = BTreeSet::from([selection("@bottom"), selection("@hair")]);
    let uniform = document.resolve(Some(&key("uniform"))).unwrap();
    assert_eq!(
        uniform.parts[&part("uniform/skirt")].hidden,
        Hidden::Everything
    );
    assert!(uniform.notices.contains(&Notice::CoversNothing {
        part: part("uniform/shirt"),
        covered: selection("@hair"),
    }));
}

#[test]
fn heels_lift_the_figure() {
    let mut document = sample();
    for (name, height) in [("uniform/shirt", 0.02), ("uniform/skirt", 0.06)] {
        let held = document.part_mut(&part(name)).unwrap();
        held.definition.covers.floor_offset = Some(height);
    }
    let uniform = document.resolve(Some(&key("uniform"))).unwrap();
    assert_eq!(uniform.floor_offset, 0.06);
    assert!(
        uniform
            .notices
            .iter()
            .any(|notice| matches!(notice, Notice::FloorOffsets { .. }))
    );
}

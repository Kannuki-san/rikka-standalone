use std::collections::{BTreeMap, BTreeSet};

use rikka_rk3d::{
    Document, ElementNames, ElementRef, KeyMaker, Mention, PartDefinition, PartRef, Scope, Swing,
};

use crate::Told;
use crate::bench::Bench;

fn used(document: &Document, place: &PartRef) -> BTreeSet<ElementRef> {
    let home = Scope::Part(place.clone());
    let Some(part) = document.part(place) else {
        return BTreeSet::new();
    };
    let mut used = BTreeSet::new();
    if let Some(weights) = &part.mesh.weights {
        let joints = weights.joints.iter().zip(weights.used_joints());
        used.extend(
            joints
                .filter(|(_, pulls)| *pulls)
                .map(|(joint, _)| joint.resolved(&home)),
        );
    }
    let attach = part.definition.attach.iter();
    used.extend(attach.map(|bone| bone.resolved(&home)));
    used
}

fn moving(document: &Document, from: &PartRef, to: &PartRef) -> BTreeSet<ElementRef> {
    let home = Scope::Part(from.clone());
    let Some(part) = document.part(from) else {
        return BTreeSet::new();
    };
    let elsewhere: BTreeSet<ElementRef> = document
        .parts()
        .map(|(place, _)| place)
        .filter(|place| place != to)
        .flat_map(|place| used(document, &place))
        .collect();
    let wanted = used(document, to);
    let bones: Vec<(ElementRef, Option<ElementRef>)> = part
        .definition
        .bones
        .iter()
        .map(|bone| {
            let own = from.element(bone.key.clone());
            (own, bone.parent.as_ref().map(|above| above.resolved(&home)))
        })
        .collect();
    let mut stays: BTreeSet<ElementRef> = BTreeSet::new();
    let mut goes: BTreeSet<ElementRef> = BTreeSet::new();
    for (bone, _) in &bones {
        let mut above = Some(bone.clone());
        while let Some(here) = above {
            let Some((_, next)) = bones.iter().find(|(known, _)| *known == here) else {
                break;
            };
            if elsewhere.contains(bone) {
                stays.insert(here.clone());
            }
            if wanted.contains(bone) {
                goes.insert(here);
            }
            above = next.clone();
        }
    }
    let mut moved: BTreeSet<ElementRef> = goes.difference(&stays).cloned().collect();
    loop {
        let before = moved.len();
        for (bone, above) in &bones {
            if above.as_ref().is_some_and(|above| moved.contains(above)) {
                moved.insert(bone.clone());
            }
        }
        if moved.len() == before {
            break;
        }
    }
    let strands = part
        .definition
        .swings
        .iter()
        .flat_map(|swing| &swing.strands);
    let mut parted: Vec<Vec<ElementRef>> = strands
        .map(|strand| strand.iter().map(|bone| bone.resolved(&home)).collect())
        .collect();
    loop {
        let before = parted.len();
        parted.retain(|strand: &Vec<ElementRef>| {
            let is_whole = strand.iter().all(|bone| moved.contains(bone));
            if !is_whole {
                moved.retain(|bone| !strand.contains(bone));
            }
            is_whole
        });
        if parted.len() == before {
            return moved;
        }
    }
}

pub(crate) fn hand_over_bones(bench: &mut Bench, from: &PartRef, to: &PartRef) -> Told<()> {
    let moved = moving(&bench.document, from, to);
    if !moved.is_empty() {
        rename(&mut bench.document, from, to, &moved);
        let count = moved.len();
        bench.note(format!("{count} bones of {from} went to {to}"));
    }
    let requires = used(&bench.document, to)
        .into_iter()
        .chain(outside(&bench.definition(to)?.clone(), to))
        .filter_map(|bone| match bone.scope {
            Scope::Part(part) if part != *to => Some(part),
            _ => None,
        });
    let requires: BTreeSet<PartRef> = requires.collect();
    for part in requires {
        if bench.definition(to)?.requires.insert(part.clone()) {
            bench.note(format!("{to} hangs on bones of {part}, so it needs it"));
        }
    }
    Ok(())
}

fn outside(definition: &PartDefinition, home: &PartRef) -> Vec<ElementRef> {
    let home = Scope::Part(home.clone());
    let parents = definition
        .bones
        .iter()
        .filter_map(|bone| bone.parent.as_ref());
    let colliders = definition.swings.iter().flat_map(|swing| &swing.colliders);
    parents
        .chain(colliders)
        .map(|element| element.resolved(&home))
        .collect()
}

fn rename(document: &mut Document, from: &PartRef, to: &PartRef, moved: &BTreeSet<ElementRef>) {
    let home = Scope::Part(from.clone());
    let taken = document
        .part(to)
        .map(|part| part.definition.bones.iter().map(|bone| bone.key.clone()))
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let mut keys = KeyMaker::with_taken(taken.iter());
    let names: BTreeMap<ElementRef, ElementRef> = moved
        .iter()
        .map(|bone| {
            let key = keys.make(bone.key.as_str(), "bone");
            (bone.clone(), to.element(key))
        })
        .collect();
    let Some(source) = document.part_mut(from) else {
        return;
    };
    for (_, mesh) in source.meshes_mut() {
        if let Some(weights) = &mut mesh.weights {
            weights.drop_unused();
        }
    }
    let definition = &mut source.definition;
    let is_moved = |bone: &ElementRef| moved.contains(&bone.resolved(&home));
    let mut bones = Vec::new();
    definition.bones.retain(|bone| {
        let goes = moved.contains(&from.element(bone.key.clone()));
        if goes {
            bones.push(bone.clone());
        }
        !goes
    });
    let mut swings = Vec::new();
    definition.swings.retain_mut(|swing| {
        let (goes, stays): (Vec<_>, Vec<_>) = std::mem::take(&mut swing.strands)
            .into_iter()
            .partition(|strand| !strand.is_empty() && strand.iter().all(is_moved));
        swing.strands = stays;
        if !goes.is_empty() {
            swings.push(Swing {
                strands: goes,
                ..swing.clone()
            });
        }
        !swing.strands.is_empty()
    });
    let mut constraints = Vec::new();
    definition.constraints.retain(|constraint| {
        let goes = is_moved(&constraint.bone);
        if goes {
            constraints.push(constraint.clone());
        }
        !goes
    });
    for bone in &mut bones {
        bone.parent = bone.parent.as_ref().map(|above| above.resolved(&home));
        if let Some(name) = names.get(&from.element(bone.key.clone())) {
            bone.key = name.key.clone();
        }
    }
    for swing in &mut swings {
        for bone in swing.strands.iter_mut().flatten() {
            *bone = bone.resolved(&home);
        }
        for collider in &mut swing.colliders {
            *collider = collider.resolved(&home);
        }
    }
    for constraint in &mut constraints {
        constraint.bone = constraint.bone.resolved(&home);
    }
    if let Some(target) = document.part_mut(to) {
        target.definition.bones.extend(bones);
        target.definition.swings.extend(swings);
        target.definition.constraints.extend(constraints);
    }
    document.rewrite(|home, mention| {
        if let Mention::Element(ElementNames::Bone, element) = mention
            && let Some(new) = names.get(&element.resolved(home))
        {
            *element = match new.scope == *home {
                true => ElementRef::local(new.key.clone()),
                false => new.clone(),
            };
        }
    });
}

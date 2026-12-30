use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use glam::Vec4;

use crate::document::{
    AnimationTarget, Bone, Closure, Collider, Constraint, Document, Expression, Garment, HoldTo,
    Material, Overlap, PaintNode, Part, Rule, Swing, TextureUse, WorldUp,
};
use crate::key::Key;
use crate::mesh::Mesh;
use crate::reference::{ElementRef, Owner, PartRef, Scope, Selection};
use crate::store::layout;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ElementKind {
    Bone,
    Morph,
    Material,
    Image,
    Region,
    Path,
    Collider,
    Control,
}

#[derive(Debug)]
pub(crate) enum Reference<'a> {
    Element(ElementKind, &'a mut ElementRef),
    Part(&'a mut PartRef),
    Selection(&'a mut Selection),
    Expression(&'a mut Key),
    Shape(&'a mut Key),
    Outfit(&'a mut Key),
    Level(&'a mut Key),
    Slot(Option<&'a PartRef>, &'a mut Key),
}

#[derive(Clone, Debug)]
pub(crate) struct Site {
    pub(crate) document: String,
    pub(crate) subject: String,
    pub(crate) home: Scope,
}

pub(crate) type Visitor<'a> = dyn FnMut(&Site, Reference<'_>) -> bool + 'a;

struct Walk<'v, 'f> {
    visitor: &'v mut Visitor<'f>,
    site: Site,
}

pub(crate) fn visit(document: &mut Document, visitor: &mut Visitor<'_>) {
    let body = Scope::Owner(Owner::Body);
    let mut walk = Walk {
        visitor,
        site: Site {
            document: layout::MODEL.to_owned(),
            subject: String::new(),
            home: body.clone(),
        },
    };
    walk.optional(&mut document.info.default_outfit, |walk, outfit| {
        walk.see(Reference::Outfit(outfit))
    });
    walk.enter(layout::POSES, body.clone());
    for (key, pose) in &mut document.poses {
        walk.at(key);
        walk.keyed(&mut pose.bones, ElementKind::Bone);
        walk.map(&mut pose.shapes, |walk, shape, _| {
            walk.see(Reference::Shape(shape))
        });
        walk.map(&mut pose.expressions, |walk, expression, _| {
            walk.see(Reference::Expression(expression))
        });
    }
    for (key, animation) in &mut document.animations {
        walk.enter(&layout::animation(key), body.clone());
        animation
            .channels
            .retain_mut(|channel| match &mut channel.target {
                AnimationTarget::Translation { bone }
                | AnimationTarget::Rotation { bone }
                | AnimationTarget::Scale { bone } => walk.element(ElementKind::Bone, bone),
                AnimationTarget::Morph { morph } => walk.element(ElementKind::Morph, morph),
                AnimationTarget::Expression { expression } => {
                    walk.see(Reference::Expression(expression))
                }
                AnimationTarget::Visibility { part } => walk.see(Reference::Part(part)),
                AnimationTarget::Number { .. } => true,
            });
    }
    walk.body(document);
    for (key, outfit) in &mut document.outfits {
        let owner = Owner::Outfit(key.clone());
        walk.outfit(key, &mut outfit.definition);
        walk.materials(&owner, &mut outfit.materials.materials);
        walk.parts(&owner, &mut outfit.parts);
    }
}

impl Walk<'_, '_> {
    fn enter(&mut self, document: &str, home: Scope) {
        self.site.document = document.to_owned();
        self.site.home = home;
        self.site.subject.clear();
    }

    fn at(&mut self, subject: &impl ToString) {
        self.site.subject = subject.to_string();
    }

    fn see(&mut self, reference: Reference<'_>) -> bool {
        (self.visitor)(&self.site, reference)
    }

    fn element(&mut self, kind: ElementKind, element: &mut ElementRef) -> bool {
        self.see(Reference::Element(kind, element))
    }

    fn optional<T>(
        &mut self,
        value: &mut Option<T>,
        mut keeps: impl FnMut(&mut Self, &mut T) -> bool,
    ) {
        if let Some(held) = value
            && !keeps(self, held)
        {
            *value = None;
        }
    }

    fn set<T: Ord>(
        &mut self,
        set: &mut BTreeSet<T>,
        mut keeps: impl FnMut(&mut Self, &mut T) -> bool,
    ) {
        *set = std::mem::take(set)
            .into_iter()
            .filter_map(|mut item| keeps(self, &mut item).then_some(item))
            .collect();
    }

    fn map<K: Ord, V>(
        &mut self,
        map: &mut BTreeMap<K, V>,
        mut keeps: impl FnMut(&mut Self, &mut K, &mut V) -> bool,
    ) {
        *map = std::mem::take(map)
            .into_iter()
            .filter_map(|(mut key, mut value)| {
                keeps(self, &mut key, &mut value).then_some((key, value))
            })
            .collect();
    }

    fn keyed<V>(&mut self, map: &mut BTreeMap<ElementRef, V>, kind: ElementKind) {
        self.map(map, |walk, element, _| walk.element(kind, element));
    }

    fn elements(&mut self, list: &mut Vec<ElementRef>, kind: ElementKind) {
        list.retain_mut(|element| self.element(kind, element));
    }

    fn overlaps(&mut self, overlaps: &mut Vec<Overlap>) {
        overlaps.retain_mut(|overlap| {
            self.see(Reference::Selection(&mut overlap.region))
                & self.see(Reference::Selection(&mut overlap.against))
        });
    }

    fn body(&mut self, document: &mut Document) {
        let home = Scope::Owner(Owner::Body);
        let body = &mut document.body;
        self.enter(layout::BODY, home.clone());
        self.set(&mut body.definition.wear, |walk, part| {
            walk.see(Reference::Part(part))
        });
        for (key, shape) in &mut body.definition.shapes {
            self.at(key);
            shape
                .morphs
                .retain_mut(|bind| self.element(ElementKind::Morph, &mut bind.morph));
            shape
                .bones
                .retain_mut(|bind| self.element(ElementKind::Bone, &mut bind.bone));
        }
        self.enter(layout::SKELETON, home.clone());
        self.bones(&mut body.skeleton.bones);
        self.constraints(&mut body.skeleton.constraints);
        self.colliders(&mut body.skeleton.colliders);
        for group in &mut body.skeleton.groups {
            self.at(&group.key);
            self.elements(&mut group.bones, ElementKind::Bone);
        }
        self.enter(layout::EXPRESSIONS, home);
        for expression in &mut body.expressions {
            self.expression(expression);
        }
        self.materials(&Owner::Body, &mut body.materials.materials);
        self.parts(&Owner::Body, &mut body.parts);
    }

    fn outfit(&mut self, key: &Key, outfit: &mut crate::document::OutfitDefinition) {
        self.enter(
            &layout::outfit(key),
            Scope::Owner(Owner::Outfit(key.clone())),
        );
        self.optional(&mut outfit.extends, |walk, parent| {
            walk.see(Reference::Outfit(parent))
        });
        self.map(&mut outfit.replace, |walk, old, new| {
            walk.see(Reference::Part(old)) & walk.see(Reference::Part(new))
        });
        for parts in [&mut outfit.remove, &mut outfit.wear, &mut outfit.optional] {
            self.set(parts, |walk, part| walk.see(Reference::Part(part)));
        }
        self.map(&mut outfit.materials, |walk, slot, material| {
            let Scope::Part(part) = &mut slot.scope else {
                return false;
            };
            let named = part.clone();
            walk.see(Reference::Slot(Some(&named), &mut slot.key))
                & walk.see(Reference::Part(part))
                & walk.element(ElementKind::Material, material)
        });
        self.keyed(&mut outfit.morphs, ElementKind::Morph);
        self.map(&mut outfit.body, |walk, shape, _| {
            walk.see(Reference::Shape(shape))
        });
        self.overlaps(&mut outfit.overlaps);
    }

    fn bones(&mut self, bones: &mut [Bone]) {
        for bone in bones {
            self.at(&bone.key);
            self.optional(&mut bone.parent, |walk, parent| {
                walk.element(ElementKind::Bone, parent)
            });
        }
    }

    fn constraints(&mut self, constraints: &mut Vec<Constraint>) {
        constraints.retain_mut(|constraint| {
            self.at(&constraint.key);
            self.element(ElementKind::Bone, &mut constraint.bone) & self.rule(&mut constraint.rule)
        });
    }

    fn rule(&mut self, rule: &mut Rule) -> bool {
        let bone = ElementKind::Bone;
        match rule {
            Rule::Position { sources, .. }
            | Rule::Rotation { sources, .. }
            | Rule::Scale { sources, .. } => {
                sources.retain_mut(|source| self.element(bone, &mut source.bone));
                !sources.is_empty()
            }
            Rule::Parent { sources, .. } => {
                sources.retain_mut(|source| self.element(bone, &mut source.bone));
                !sources.is_empty()
            }
            Rule::Aim {
                sources, world_up, ..
            } => {
                sources.retain_mut(|source| self.element(bone, &mut source.bone));
                if let WorldUp::Bone { bone: up } | WorldUp::BoneAxis { bone: up, .. } = world_up
                    && !self.element(bone, up)
                {
                    *world_up = WorldUp::Scene;
                }
                !sources.is_empty()
            }
            Rule::LookAt { sources, up, .. } => {
                sources.retain_mut(|source| self.element(bone, &mut source.bone));
                self.optional(up, |walk, up| walk.element(bone, up));
                !sources.is_empty()
            }
            Rule::Roll { source, .. } | Rule::Grant { source, .. } => self.element(bone, source),
            Rule::Ik { goal, links, .. } => {
                links.retain_mut(|link| self.element(bone, &mut link.bone));
                self.element(bone, goal)
            }
        }
    }

    fn colliders(&mut self, colliders: &mut Vec<Collider>) {
        colliders.retain_mut(|collider| {
            self.at(&collider.key);
            self.element(ElementKind::Bone, &mut collider.bone)
        });
    }

    fn expression(&mut self, expression: &mut Expression) {
        self.at(&expression.key);
        expression
            .morphs
            .retain_mut(|bind| self.element(ElementKind::Morph, &mut bind.morph));
        expression
            .materials
            .retain_mut(|bind| match &mut bind.material {
                Some(material) => self.element(ElementKind::Material, material),
                None => true,
            });
        expression
            .textures
            .retain_mut(|bind| self.element(ElementKind::Material, &mut bind.material));
        expression
            .bones
            .retain_mut(|bind| self.element(ElementKind::Bone, &mut bind.bone));
        expression
            .expressions
            .retain_mut(|bind| self.see(Reference::Expression(&mut bind.expression)));
    }

    fn materials(&mut self, owner: &Owner, materials: &mut BTreeMap<Key, Material>) {
        self.enter(&layout::materials(owner), Scope::Owner(owner.clone()));
        for (key, material) in materials {
            self.at(key);
            let image = ElementKind::Image;
            let textures = &mut material.textures;
            let mut lost = BTreeSet::new();
            textures.retain(|slot, texture: &mut TextureUse| {
                let keeps = self.element(image, &mut texture.image);
                if !keeps {
                    lost.insert(*slot);
                }
                keeps
            });
            if let Some(paint) = &mut material.paint {
                paint.outputs.retain(|slot, _| !lost.contains(slot));
                for node in paint.nodes.values_mut() {
                    self.paint(node);
                }
            }
        }
    }

    fn paint(&mut self, node: &mut PaintNode) {
        let is_lost = node
            .image_mut()
            .is_some_and(|image| !self.element(ElementKind::Image, image));
        if is_lost {
            *node = PaintNode::Color { color: Vec4::ZERO };
        }
    }

    fn parts(&mut self, owner: &Owner, parts: &mut BTreeMap<Key, Arc<Part>>) {
        for (key, part) in parts {
            let place = PartRef::new(owner.clone(), key.clone());
            self.enter(&layout::part(&place), Scope::Part(place.clone()));
            self.part(Arc::make_mut(part));
        }
    }

    fn part(&mut self, part: &mut Part) {
        let definition = &mut part.definition;
        self.optional(&mut definition.attach, |walk, bone| {
            walk.element(ElementKind::Bone, bone)
        });
        self.set(&mut definition.requires, |walk, part| {
            walk.see(Reference::Part(part))
        });
        for slot in &mut definition.materials {
            self.at(&slot.key);
            self.element(ElementKind::Material, &mut slot.material);
        }
        self.bones(&mut definition.bones);
        self.constraints(&mut definition.constraints);
        self.at(&"covers");
        self.set(&mut definition.covers.hide, |walk, region| {
            walk.see(Reference::Selection(region))
        });
        self.keyed(&mut definition.covers.morphs, ElementKind::Morph);
        self.at(&"follows");
        self.map(&mut definition.follows, |walk, morph, source| {
            walk.element(ElementKind::Morph, morph) & walk.element(ElementKind::Control, source)
        });
        if let Some(garment) = &mut definition.garment {
            self.garment(garment);
        }
        definition.swings.retain_mut(|swing| self.swing(swing));
        self.colliders(&mut definition.colliders);
        self.at(&"overlaps");
        self.overlaps(&mut definition.overlaps);
        self.at(&"expect");
        let expect = &mut definition.expect;
        for regions in [&mut expect.openings, &mut expect.rigid] {
            self.set(regions, |walk, region| {
                walk.element(ElementKind::Region, region)
            });
        }
        expect.self_intersection.retain_mut(|[one, other]| {
            self.element(ElementKind::Region, one) & self.element(ElementKind::Region, other)
        });
        self.set(&mut expect.allowed_bones, |walk, bone| {
            walk.element(ElementKind::Bone, bone)
        });
        if let Some(symmetry) = &mut expect.symmetry {
            self.set(&mut symmetry.except, |walk, region| {
                walk.element(ElementKind::Region, region)
            });
        }
        self.map(&mut expect.level_max_triangles, |walk, level, _| {
            walk.see(Reference::Level(level))
        });
        self.at(&"mesh");
        self.mesh(&mut part.mesh);
        if let Some(construction) = &mut part.construction {
            self.at(&"cage");
            self.mesh(&mut construction.cage);
            construction.modifiers.retain_mut(|modifier| {
                self.at(&modifier.key);
                match modifier.operation.part_mut() {
                    Some(part) => self.see(Reference::Part(part)),
                    None => true,
                }
            });
        }
        self.map(&mut part.levels, |walk, level, mesh| {
            walk.at(level);
            let keeps = walk.see(Reference::Level(level));
            walk.mesh(mesh);
            keeps
        });
    }

    fn garment(&mut self, garment: &mut Garment) {
        let (path, region) = (ElementKind::Path, ElementKind::Region);
        self.at(&"garment");
        self.keyed(&mut garment.fabrics, region);
        garment.holds.retain_mut(|hold| {
            self.at(&hold.key);
            let is_held = match &mut hold.to {
                HoldTo::Body => true,
                HoldTo::Part { part } => self.see(Reference::Part(part)),
            };
            self.element(region, &mut hold.region) & is_held
        });
        garment.elastics.retain_mut(|elastic| {
            self.at(&elastic.key);
            self.element(path, &mut elastic.path)
        });
        let mut lost = BTreeSet::new();
        garment.openings.retain_mut(|opening| {
            self.at(&opening.key);
            let [over, under] = &mut opening.edges;
            let keeps = self.element(path, over) & self.element(path, under);
            if !keeps {
                lost.insert(opening.key.clone());
            }
            keeps
        });
        garment.fasteners.retain_mut(|fastener| {
            self.at(&fastener.key);
            self.optional(&mut fastener.shown, |walk, shown| {
                walk.element(region, shown)
            });
            self.closure(&mut fastener.closure, &lost)
        });
    }

    fn closure(&mut self, closure: &mut Closure, lost: &BTreeSet<Key>) -> bool {
        let path = ElementKind::Path;
        if let Closure::Lacing { eyelets, .. } = closure {
            eyelets.retain_mut(|[one, other]| {
                self.element(path, &mut one.path) & self.element(path, &mut other.path)
            });
            return !eyelets.is_empty();
        }
        let mut keeps = true;
        for point in closure.points_mut() {
            keeps &= self.element(path, &mut point.path);
        }
        match closure {
            Closure::Zipper { opening, .. } => !lost.contains(opening),
            Closure::Tape {
                sides: [one, other],
            } => self.element(ElementKind::Region, one) & self.element(ElementKind::Region, other),
            Closure::Buckle { strap, .. } => self.element(path, strap) & keeps,
            Closure::Tie {
                ends: [one, other], ..
            } => self.element(path, one) & self.element(path, other) & keeps,
            Closure::Button { .. }
            | Closure::Snap { .. }
            | Closure::Hook { .. }
            | Closure::Lacing { .. } => keeps,
        }
    }

    fn swing(&mut self, swing: &mut Swing) -> bool {
        self.at(&swing.key);
        swing.strands.retain_mut(|strand| {
            self.elements(strand, ElementKind::Bone);
            !strand.is_empty()
        });
        self.elements(&mut swing.colliders, ElementKind::Collider);
        !swing.strands.is_empty()
    }

    fn mesh(&mut self, mesh: &mut Mesh) {
        let Some(weights) = &mut mesh.weights else {
            return;
        };
        let kept: Vec<bool> = weights
            .joints
            .iter_mut()
            .map(|joint| self.element(ElementKind::Bone, joint))
            .collect();
        if kept.contains(&false) {
            weights.retain_joints(&kept);
        }
    }
}

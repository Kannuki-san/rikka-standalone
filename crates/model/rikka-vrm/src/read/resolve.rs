use std::collections::HashMap;

use rikka_model_core::ImportCtx;
use rikka_model_core::MaterialId;
use rikka_model_core::MeshId;
use rikka_model_core::Model;
use rikka_model_core::NodeId;
use rikka_model_core::Warning;

pub(super) struct Resolved<'a> {
    model: &'a Model,
    meshes: &'a [Option<MeshId>],
    wearers: HashMap<MeshId, Vec<NodeId>>,
    materials: HashMap<&'a str, MaterialId>,
}

impl<'a> Resolved<'a> {
    pub(super) fn new(model: &'a Model, meshes: &'a [Option<MeshId>]) -> Self {
        let mut wearers: HashMap<MeshId, Vec<NodeId>> = HashMap::new();
        for (index, node) in model.nodes.iter().enumerate() {
            if let Some(mesh) = node.mesh {
                wearers.entry(mesh).or_default().push(NodeId(index as u32));
            }
        }
        let mut materials = HashMap::new();
        for (index, material) in model.materials.iter().enumerate() {
            let id = MaterialId(index as u32);
            materials.entry(material.name.as_str()).or_insert(id);
        }
        Self {
            model,
            meshes,
            wearers,
            materials,
        }
    }

    pub(super) fn model(&self) -> &'a Model {
        self.model
    }

    pub(super) fn node(&self, index: u32, what: &str, ctx: &mut ImportCtx<'_>) -> Option<NodeId> {
        match (index as usize) < self.model.nodes.len() {
            true => Some(NodeId(index)),
            false => {
                ctx.warn(Warning::Repaired(format!(
                    "skipping {what}: missing node {index}"
                )));
                None
            }
        }
    }

    pub(super) fn material(
        &self,
        index: u32,
        what: &str,
        ctx: &mut ImportCtx<'_>,
    ) -> Option<MaterialId> {
        match (index as usize) < self.model.materials.len() {
            true => Some(MaterialId(index)),
            false => {
                ctx.warn(Warning::Repaired(format!(
                    "skipping {what}: missing material {index}"
                )));
                None
            }
        }
    }

    pub(super) fn morph(
        &self,
        node: NodeId,
        index: u32,
        what: &str,
        ctx: &mut ImportCtx<'_>,
    ) -> Option<()> {
        let target_count = self
            .model
            .node(node)
            .mesh
            .map(|mesh| self.model.mesh(mesh).morph_targets.len())
            .unwrap_or(0);
        match (index as usize) < target_count {
            true => Some(()),
            false => {
                ctx.warn(Warning::Repaired(format!(
                    "skipping {what}: morph target {index} out of range for {target_count}"
                )));
                None
            }
        }
    }

    pub(super) fn mesh(&self, index: u32) -> Option<MeshId> {
        self.meshes.get(index as usize).copied().flatten()
    }

    pub(super) fn nodes_of(&self, mesh: MeshId) -> &[NodeId] {
        self.wearers.get(&mesh).map_or(&[], Vec::as_slice)
    }

    pub(super) fn material_named(&self, name: &str) -> Option<MaterialId> {
        self.materials.get(name).copied()
    }
}

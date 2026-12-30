use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rikka_model_core::glam::Vec3;
use rikka_model_core::{Instance, Material, MaterialId, MeshId, Model, NodeId, ToonSurface};
use rikka_renderer::{Reclaimer, Renderer};
use rikka_renderer_3d::Three;
use rikka_renderer_3d::{MaterialDesc, MaterialId as GpuMaterial, MeshId as GpuMesh, Reclaim3d};

use crate::error::{Error, Result};
use crate::look::ModelLook;
use crate::materials;
use crate::meshes;
use crate::options::UploadOptions;
use crate::prepared::Prepared;
use crate::styles::Dress;
use crate::textures::Textures;

#[derive(Debug)]
pub struct GpuModel {
    model: Arc<Model>,
    meshes: Vec<GpuMesh>,
    dresses: Vec<Dress>,
    options: UploadOptions,
    fallback: GpuMaterial,
    textures: Textures,
    reclaimer: Reclaimer,
    wet_offsets: Vec<u32>,
    painted: AtomicU64,
}

impl GpuModel {
    pub fn upload(renderer: &mut Renderer, model: Arc<Model>) -> Result<Self> {
        Self::upload_with(renderer, model, &UploadOptions::default())
    }

    pub fn upload_with(
        renderer: &mut Renderer,
        model: Arc<Model>,
        options: &UploadOptions,
    ) -> Result<Self> {
        Self::upload_prepared(renderer, Prepared::new(model, options))
    }

    pub fn upload_prepared(renderer: &mut Renderer, prepared: Prepared) -> Result<Self> {
        let Prepared {
            model,
            options,
            pictures,
            outline_normals,
        } = prepared;
        let fallback = materials::fallback()
            .and_then(|fallback| renderer.three().create_material(fallback))
            .map_err(Error::material)?;
        let mut built = Self {
            wet_offsets: wet_offsets(&model),
            model,
            meshes: Vec::new(),
            dresses: Vec::new(),
            options,
            fallback,
            textures: Textures::upload(renderer, pictures),
            reclaimer: renderer.reclaimer(),
            painted: AtomicU64::new(0),
        };
        match built.fill(renderer, outline_normals) {
            Ok(()) => Ok(built),
            Err(error) => {
                built.destroy(renderer);
                Err(error)
            }
        }
    }

    pub fn destroy(self, renderer: &mut Renderer) {
        drop(self);
        renderer.reclaim();
    }

    #[must_use]
    pub fn model(&self) -> &Arc<Model> {
        &self.model
    }

    #[must_use]
    pub fn instance(&self) -> Instance {
        Instance::new(Arc::clone(&self.model))
    }

    #[must_use]
    pub fn mesh(&self, mesh: MeshId) -> Option<GpuMesh> {
        self.meshes.get(mesh.index()).copied()
    }

    #[must_use]
    pub fn material(&self, material: Option<MaterialId>) -> GpuMaterial {
        material
            .and_then(|id| self.dresses.get(id.index()))
            .map_or(self.fallback, |dress| dress.body)
    }

    #[must_use]
    pub fn wet_vertices(&self) -> u32 {
        self.wet_offsets.last().copied().unwrap_or(0)
    }

    #[must_use]
    pub fn wet_offset(&self, node: NodeId) -> Option<u32> {
        self.model.nodes.get(node.index())?.mesh?;
        self.wet_offsets.get(node.index()).copied()
    }

    #[must_use]
    pub fn outline(&self, material: Option<MaterialId>) -> Option<GpuMaterial> {
        self.dresses.get(material?.index())?.line
    }

    #[must_use]
    pub fn is_outlined(&self, material: MaterialId) -> bool {
        self.outline(Some(material)).is_some()
    }

    #[must_use]
    pub fn preset(&self, material: MaterialId) -> Option<&str> {
        let name = self.dress(material)?.styled.template().name();
        rikka_shader_presets_gpu::keys()
            .any(|key| key == name)
            .then_some(name)
    }

    #[must_use]
    pub fn class(&self, material: MaterialId) -> Option<ToonSurface> {
        self.dress(material)?.surface
    }

    #[must_use]
    pub fn look(&self) -> ModelLook {
        self.options.look
    }

    /// Shades every material anew, dropping what [`GpuModel::apply_style`] gave single ones.
    ///
    /// Outlines a look adds to meshes the model itself does not outline need the normals that
    /// [`UploadOptions::outlining`] bakes; without them hard edges split the line.
    pub fn set_look(&mut self, renderer: &mut Renderer, look: ModelLook) -> Result<()> {
        if self.look() == look {
            return Ok(());
        }
        let worn = self.dressed(renderer, look)?;
        for dress in std::mem::replace(&mut self.dresses, worn) {
            dress.reclaim(&self.reclaimer);
        }
        self.options.look = look;
        self.repaint();
        Ok(())
    }

    pub(crate) fn reclaimer(&self) -> Reclaimer {
        self.reclaimer.clone()
    }

    pub(crate) fn dresses(&self) -> &[Dress] {
        &self.dresses
    }

    pub(crate) fn dress(&self, material: MaterialId) -> Option<&Dress> {
        self.dresses.get(material.index())
    }

    pub(crate) fn replace(
        &mut self,
        material: MaterialId,
        body: GpuMaterial,
        line: Option<GpuMaterial>,
        styled: MaterialDesc,
    ) {
        let dress = &mut self.dresses[material.index()];
        self.reclaimer
            .material(std::mem::replace(&mut dress.body, body));
        if let Some(old) = std::mem::replace(&mut dress.line, line) {
            self.reclaimer.material(old);
        }
        dress.styled = styled;
    }

    /// Paints the materials anew with the next [`GpuModel::refresh_materials`], for an instance
    /// that takes the place of another.
    pub fn repaint(&self) {
        self.painted.store(u64::MAX, Ordering::Relaxed);
    }

    pub fn refresh_materials(&self, renderer: &mut Renderer, instance: &Instance) -> Result<()> {
        let Some(tints) = instance.tints() else {
            return Ok(());
        };
        if self.painted.load(Ordering::Relaxed) == tints.revision() {
            return Ok(());
        }
        let look = self.look();
        for (id, material) in tints.iter() {
            let Some(dress) = self.dress(id) else {
                continue;
            };
            let surface = dress.surface;
            let mut values = look.values(material, surface, self.has_occlusion(id));
            values.retain(|(name, value)| {
                dress.styled.value(name).is_some_and(|styled| {
                    std::mem::discriminant(styled) == std::mem::discriminant(value)
                })
            });
            for (gpu, state) in [
                (Some(dress.body), look.state(material, surface)),
                (dress.line, look.outline_state(material, surface)),
            ] {
                let Some(gpu) = gpu else {
                    continue;
                };
                let mut three = renderer.three();
                three
                    .set_material_values(gpu, &values)
                    .map_err(Error::material)?;
                three
                    .set_material_state(gpu, state)
                    .map_err(Error::material)?;
            }
        }
        self.painted.store(tints.revision(), Ordering::Relaxed);
        Ok(())
    }

    fn fill(
        &mut self,
        renderer: &mut Renderer,
        outline_normals: Vec<Option<Vec<Vec3>>>,
    ) -> Result<()> {
        self.dresses = self.dressed(renderer, self.look())?;
        let model = Arc::clone(&self.model);
        for (mesh, outline_normals) in model.meshes.iter().zip(outline_normals) {
            let uploaded =
                meshes::upload(renderer, mesh, outline_normals.as_deref().unwrap_or(&[]))?;
            self.meshes.push(uploaded);
        }
        Ok(())
    }

    fn dressed(&self, renderer: &mut Renderer, look: ModelLook) -> Result<Vec<Dress>> {
        let has_lines = materials::has_authored_lines(&self.model);
        let mut made = Vec::with_capacity(self.model.materials.len());
        for material in &self.model.materials {
            match self.dress_for(renderer, look, material, has_lines) {
                Ok(dress) => made.push(dress),
                Err(error) => {
                    for dress in made {
                        dress.reclaim(&self.reclaimer);
                    }
                    return Err(error);
                }
            }
        }
        Ok(made)
    }

    fn dress_for(
        &self,
        renderer: &mut Renderer,
        look: ModelLook,
        material: &Material,
        has_authored_lines: bool,
    ) -> Result<Dress> {
        let surface = look.surface(&self.model, material);
        let bindings = materials::bind(&self.model, material, &mut |picture| {
            self.textures.get(picture)
        });
        let filtering = |sampler| self.options.filtering(sampler);
        let desc = look
            .describe(material, surface, &bindings, filtering)
            .map_err(Error::material)?;
        let outline = look
            .outlined(material, surface, has_authored_lines)
            .then(|| look.describe_outline(&desc, material, surface));
        Dress::new(renderer, desc, outline, surface)
    }

    fn has_occlusion(&self, material: MaterialId) -> bool {
        self.model
            .materials
            .get(material.index())
            .and_then(|material| {
                material
                    .textures
                    .metallic_roughness
                    .or(material.textures.occlusion)
            })
            .is_some()
    }
}

fn wet_offsets(model: &Model) -> Vec<u32> {
    let mut total = 0u32;
    let mut offsets = Vec::with_capacity(model.nodes.len() + 1);
    for node in &model.nodes {
        offsets.push(total);
        if let Some(mesh) = node.mesh {
            total = total.saturating_add(model.mesh(mesh).vertices.positions.len() as u32);
        }
    }
    offsets.push(total);
    offsets
}

impl Drop for GpuModel {
    fn drop(&mut self) {
        for mesh in self.meshes.drain(..) {
            self.reclaimer.mesh(mesh);
        }
        for texture in self.textures.take_uploaded() {
            self.reclaimer.texture(texture);
        }
        for dress in self.dresses.drain(..) {
            dress.reclaim(&self.reclaimer);
        }
        self.reclaimer.material(self.fallback);
    }
}

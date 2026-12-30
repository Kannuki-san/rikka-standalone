use std::sync::Arc;

use rikka_model::glam::Vec4;
use rikka_model::{
    Alpha, Import, Material, MaterialId, Model, ModelBuilder, Outline, OutlineWidth, Pbr, Shading,
    Toon, ToonFlavor, ToonSurface, Transmission, Unlit, registry,
};
use rikka_model_gpu::{GpuModel, MaterialStyle, ModelLook, UploadOptions};
use rikka_renderer_3d::Value;

const MIKU: &[u8] = include_bytes!("../../rikka-mmd/assets/mmd/miku.pmx");
const AVATAR: &[u8] = include_bytes!("../../rikka-vrm/assets/avatar.vrm");

fn read(bytes: &[u8], name: &str) -> Arc<Model> {
    let model = Import::named_bytes(name, bytes.to_vec(), registry())
        .run()
        .unwrap_or_else(|error| panic!("{name} cannot be read: {error}"));
    Arc::new(model)
}

#[test]
fn toon_materials_shade_with_the_preset_of_their_format() {
    let mut renderer =
        rikka_test_renderer::renderer("rikka-model-presets-test").expect("a Vulkan 1.4 device");
    for (bytes, name, key) in [(MIKU, "miku.pmx", "mmd"), (AVATAR, "avatar.vrm", "mtoon")] {
        let model = read(bytes, name);
        let gpu = GpuModel::upload(&mut renderer, Arc::clone(&model)).expect("an uploaded model");
        let mut toon = 0;
        for (index, material) in model.materials.iter().enumerate() {
            let id = MaterialId(index as u32);
            match material.shading {
                Shading::Toon(shading) => {
                    toon += 1;
                    assert_eq!(gpu.preset(id), Some(key), "{name}: {}", material.name);
                    assert_eq!(gpu.class(id), Some(shading.surface), "{name}");
                    assert_eq!(
                        gpu.is_outlined(id),
                        shading.outline.width.is_drawn(),
                        "{name}: {}",
                        material.name
                    );
                }
                Shading::Pbr(_) | Shading::Unlit(_) => {
                    assert_eq!(gpu.preset(id), None, "{name}: {}", material.name);
                    assert_eq!(gpu.class(id), material.surface(), "{name}");
                }
            }
        }
        assert!(toon > 0, "{name} has toon materials");
        gpu.destroy(&mut renderer);
    }
}

fn physical_figure() -> Arc<Model> {
    let mut builder = ModelBuilder::new().importer("test");
    for (name, alpha) in [
        ("Head", Alpha::Opaque),
        ("Body", Alpha::Opaque),
        ("Hair", Alpha::Opaque),
        ("Eye", Alpha::Blend),
        ("Expression", Alpha::Blend),
        ("Coat", Alpha::Opaque),
    ] {
        builder.add_material(Material::new(name).alpha(alpha).shading(Shading::Pbr(Pbr {
            metallic: 0.25,
            ..Pbr::default()
        })));
    }
    builder.add_material(Material::new("Sign").shading(Shading::Unlit(Unlit::default())));
    Arc::new(builder.finish().expect("materials are a model"))
}

#[test]
fn anime_look_draws_physically_based_figures_by_the_parts_their_names_tell() {
    let mut renderer =
        rikka_test_renderer::renderer("rikka-model-presets-test").expect("a Vulkan 1.4 device");
    let model = physical_figure();
    let mut gpu = GpuModel::upload(&mut renderer, Arc::clone(&model)).expect("an uploaded model");
    gpu.set_look(&mut renderer, ModelLook::Anime)
        .expect("the look applies");
    let expected = [
        (ToonSurface::Face, true),
        (ToonSurface::Skin, true),
        (ToonSurface::Hair, true),
        (ToonSurface::Eye, false),
        (ToonSurface::Blush, false),
        (ToonSurface::Cloth, true),
    ];
    for (index, (surface, outlined)) in expected.into_iter().enumerate() {
        let id = MaterialId(index as u32);
        let name = &model.materials[index].name;
        assert_eq!(gpu.preset(id), Some("anime"), "{name}");
        assert_eq!(gpu.class(id), Some(surface), "{name}");
        assert_eq!(gpu.is_outlined(id), outlined, "{name}");
        let metalness = gpu.base(id).and_then(|desc| desc.value("base_metalness"));
        assert_eq!(metalness, Some(&Value::Float(0.25)), "{name}");
    }
    let sign = MaterialId(expected.len() as u32);
    assert_eq!(gpu.preset(sign), None, "unlit paint stays as it is");
    gpu.destroy(&mut renderer);
}

#[test]
fn anime_lines_follow_what_the_surface_really_draws() {
    let mut renderer =
        rikka_test_renderer::renderer("rikka-model-presets-test").expect("a Vulkan 1.4 device");
    let edged = |width: f32, opacity: f32| {
        Shading::Toon(Toon {
            flavor: ToonFlavor::Mmd,
            outline: Outline {
                width: OutlineWidth::Screen(width),
                opacity,
                ..Outline::default()
            },
            ..Toon::default()
        })
    };
    let mut builder = ModelBuilder::new().importer("test");
    builder.add_material(Material::new("seen").shading(edged(0.001, 1.0)));
    builder.add_material(Material::new("clear").shading(edged(0.001, 0.0)));
    builder.add_material(Material::new("thin").shading(edged(0.0, 1.0)));
    let model = Arc::new(builder.finish().expect("materials are a model"));
    let options = UploadOptions::default().look(ModelLook::Anime);
    let gpu = GpuModel::upload_with(&mut renderer, model, &options).expect("an uploaded model");
    let number = |index: u32, name: &str| match gpu.base(MaterialId(index))?.value(name)? {
        Value::Float(value) => Some(*value),
        _ => None,
    };
    assert!(number(0, "outline_width").is_some_and(|width| width > 0.0));
    assert_eq!(number(0, "outline_opacity"), Some(1.0));
    assert_eq!(number(1, "outline_opacity"), Some(0.0));
    assert_eq!(number(2, "outline_width"), Some(0.0));
    gpu.destroy(&mut renderer);

    let lens = Shading::Pbr(Pbr {
        metallic: 0.0,
        transmission: Transmission {
            weight: 0.75,
            ..Transmission::default()
        },
        ..Pbr::default()
    });
    let hair = Shading::Toon(Toon {
        surface: ToonSurface::Hair,
        ..Toon::default()
    });
    let mut builder = ModelBuilder::new().importer("test");
    builder.add_material(Material::new("Lens").shading(lens));
    builder.add_material(Material::new("Hair").alpha(Alpha::Blend).shading(hair));
    let model = Arc::new(builder.finish().expect("materials are a model"));
    let gpu = GpuModel::upload_with(&mut renderer, model, &options).expect("an uploaded model");
    let lens = gpu
        .base(MaterialId(0))
        .and_then(|desc| desc.value("base_color"));
    assert_eq!(lens, Some(&Value::from(Vec4::new(1.0, 1.0, 1.0, 0.25))));
    assert!(!gpu.is_outlined(MaterialId(0)), "a lens has no line");
    assert!(
        gpu.is_outlined(MaterialId(1)),
        "hair drawn as cut out has one"
    );
    gpu.destroy(&mut renderer);
}

#[test]
fn looks_change_back_to_what_the_format_describes() {
    let mut renderer =
        rikka_test_renderer::renderer("rikka-model-presets-test").expect("a Vulkan 1.4 device");
    for (bytes, name) in [(MIKU, "miku.pmx"), (AVATAR, "avatar.vrm")] {
        let model = read(bytes, name);
        let mut gpu =
            GpuModel::upload(&mut renderer, Arc::clone(&model)).expect("an uploaded model");
        let ids = || (0..model.materials.len()).map(|index| MaterialId(index as u32));
        let shown = |gpu: &GpuModel| -> Vec<_> {
            ids()
                .map(|id| {
                    let preset = gpu.preset(id).map(str::to_owned);
                    (preset, gpu.is_outlined(id), gpu.class(id))
                })
                .collect()
        };
        let imported = shown(&gpu);
        gpu.set_look(&mut renderer, ModelLook::Anime)
            .expect("the look applies");
        gpu.refresh_materials(&mut renderer, &gpu.instance())
            .expect("the tints of the figure reach the look");
        for (id, (_, outlined, _)) in ids().zip(&imported) {
            if matches!(model.material(id).shading, Shading::Toon(_)) {
                assert_eq!(gpu.preset(id), Some("anime"), "{name}");
            }
            assert_eq!(
                gpu.is_outlined(id),
                *outlined,
                "{name}: edges stay the author's"
            );
        }
        gpu.set_look(&mut renderer, ModelLook::Imported)
            .expect("the look applies");
        assert_eq!(shown(&gpu), imported, "{name}");
        gpu.destroy(&mut renderer);
    }
}

#[test]
fn styled_outlines_follow_the_style_over_the_model_edge() {
    let mut renderer =
        rikka_test_renderer::renderer("rikka-model-presets-test").expect("a Vulkan 1.4 device");
    let model = read(MIKU, "miku.pmx");
    let mut gpu = GpuModel::upload(&mut renderer, Arc::clone(&model)).expect("an uploaded model");
    let mtoon = rikka_shader_presets_gpu::template("mtoon").expect("a prebuilt mtoon preset");
    let ids: Vec<MaterialId> = (0..model.materials.len())
        .map(|index| MaterialId(index as u32))
        .collect();
    let bare = *ids
        .iter()
        .find(|id| !gpu.is_outlined(**id))
        .expect("a material without an edge");
    let edged = *ids
        .iter()
        .find(|id| gpu.is_outlined(**id))
        .expect("a material with an edge");
    for (material, outline, drawn) in [(bare, Some(true), true), (edged, Some(false), false)] {
        gpu.apply_style(
            &mut renderer,
            material,
            MaterialStyle {
                template: Some(&mtoon),
                outline,
                ..MaterialStyle::default()
            },
        )
        .expect("the material restyles");
        assert_eq!(gpu.is_outlined(material), drawn, "{outline:?}");
    }
    gpu.destroy(&mut renderer);
}

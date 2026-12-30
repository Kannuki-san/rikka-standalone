mod character;

use rikka_shader_graph::{Error, Graph, Library};

use crate::{Family, Preset};

use self::character::{Flavor, character};

fn mmd(library: &Library) -> Result<Graph, Error> {
    character(library, Flavor::Mmd)
}

fn mtoon(library: &Library) -> Result<Graph, Error> {
    character(library, Flavor::Mtoon)
}

pub(crate) fn presets() -> Vec<Preset> {
    vec![
        Preset {
            key: "mmd",
            title: "MMD",
            summary: "MikuMikuDance 9.32 shading: material color with ambient, toon ramp, sphere map, Blinn-Phong specular, self shadow and screen-width edges.",
            family: Family::Classic,
            build: mmd,
        },
        Preset {
            key: "mtoon",
            title: "MToon",
            summary: "VRM MToon 1.0: shade color and texture, shading shift and toony, GI equalization, parametric and matcap rim, emission, outlines in world or screen width, uv animation.",
            family: Family::Classic,
            build: mtoon,
        },
    ]
}

use crate::error::{Error, Result};
use crate::workspace::Workspace;

pub(crate) const RIKKA: &str = "rikka";

#[derive(Clone, Copy, Debug)]
pub(crate) struct Engine {
    pub(crate) key: &'static str,
    pub(crate) name: &'static str,
    pub(crate) home: Option<&'static str>,
    version: Version,
}

#[derive(Clone, Copy, Debug)]
enum Version {
    Commit,
    Crate(&'static str),
    Archive {
        package: &'static str,
        name: &'static str,
    },
    Kernel,
}

const ENGINES: [Engine; 26] = [
    Engine {
        key: RIKKA,
        name: "Rikka",
        home: Some("https://github.com/project-rikka/rikka"),
        version: Version::Commit,
    },
    Engine {
        key: "taffy",
        name: "Taffy",
        home: Some("https://github.com/DioxusLabs/taffy"),
        version: Version::Crate("taffy"),
    },
    Engine {
        key: "yoga",
        name: "Yoga",
        home: Some("https://github.com/facebook/yoga"),
        version: Version::Archive {
            package: "layout",
            name: "yoga",
        },
    },
    Engine {
        key: "box3d",
        name: "Box3D",
        home: Some("https://github.com/erincatto/box3d"),
        version: Version::Archive {
            package: "physics",
            name: "box3d",
        },
    },
    Engine {
        key: "jolt",
        name: "Jolt",
        home: Some("https://github.com/jrouwe/JoltPhysics"),
        version: Version::Archive {
            package: "physics",
            name: "jolt",
        },
    },
    Engine {
        key: "bullet",
        name: "Bullet",
        home: Some("https://github.com/bulletphysics/bullet3"),
        version: Version::Archive {
            package: "physics",
            name: "bullet",
        },
    },
    Engine {
        key: "rapier",
        name: "Rapier",
        home: Some("https://github.com/dimforge/rapier"),
        version: Version::Crate("rapier3d"),
    },
    Engine {
        key: "zbus",
        name: "D-Bus (zbus)",
        home: Some("https://github.com/dbus2/zbus"),
        version: Version::Crate("zbus"),
    },
    Engine {
        key: "unix-socket",
        name: "Unix socket",
        home: None,
        version: Version::Kernel,
    },
    Engine {
        key: "harfbuzz",
        name: "HarfBuzz",
        home: Some("https://github.com/harfbuzz/harfbuzz"),
        version: Version::Archive {
            package: "text/src/shaping",
            name: "harfbuzz",
        },
    },
    Engine {
        key: "harfrust",
        name: "HarfRust",
        home: Some("https://github.com/harfbuzz/harfrust"),
        version: Version::Crate("harfrust"),
    },
    Engine {
        key: "freetype",
        name: "FreeType",
        home: Some("https://freetype.org"),
        version: Version::Archive {
            package: "text/src/raster",
            name: "freetype",
        },
    },
    Engine {
        key: "swash",
        name: "Swash",
        home: Some("https://github.com/dfrg/swash"),
        version: Version::Crate("swash"),
    },
    Engine {
        key: "fontdue",
        name: "fontdue",
        home: Some("https://github.com/mooman219/fontdue"),
        version: Version::Crate("fontdue"),
    },
    Engine {
        key: "skrifa",
        name: "Skrifa",
        home: Some("https://github.com/googlefonts/fontations"),
        version: Version::Crate("skrifa"),
    },
    Engine {
        key: "ttf-parser",
        name: "ttf-parser",
        home: Some("https://github.com/harfbuzz/ttf-parser"),
        version: Version::Crate("ttf-parser"),
    },
    Engine {
        key: "cosmic-text",
        name: "cosmic-text",
        home: Some("https://github.com/pop-os/cosmic-text"),
        version: Version::Crate("cosmic-text"),
    },
    Engine {
        key: "parley",
        name: "Parley",
        home: Some("https://github.com/linebender/parley"),
        version: Version::Crate("parley"),
    },
    Engine {
        key: "icu4x",
        name: "ICU4X",
        home: Some("https://github.com/unicode-org/icu4x"),
        version: Version::Crate("icu_segmenter"),
    },
    Engine {
        key: "unicode-rs",
        name: "unicode-rs",
        home: Some("https://github.com/unicode-rs"),
        version: Version::Crate("unicode-segmentation"),
    },
    Engine {
        key: "gpui",
        name: "GPUI",
        home: Some("https://www.gpui.rs"),
        version: Version::Crate("gpui-pre"),
    },
    Engine {
        key: "gpui-fast",
        name: "gpui-fast",
        home: Some("https://crates.io/crates/gpui-fast"),
        version: Version::Crate("gpui-fast"),
    },
    Engine {
        key: "egui",
        name: "egui",
        home: Some("https://github.com/emilk/egui"),
        version: Version::Crate("egui"),
    },
    Engine {
        key: "iced",
        name: "iced",
        home: Some("https://github.com/iced-rs/iced"),
        version: Version::Crate("iced"),
    },
    Engine {
        key: "bui",
        name: "BUI (CPU)",
        home: Some("https://github.com/ppmpreetham/BUI"),
        version: Version::Crate("blenderui"),
    },
    Engine {
        key: "bui-gpu",
        name: "BUI (OpenGL)",
        home: Some("https://github.com/ppmpreetham/BUI"),
        version: Version::Crate("blenderui"),
    },
];

impl Engine {
    pub(crate) fn named(key: &str) -> Result<&'static Engine> {
        ENGINES
            .iter()
            .find(|engine| engine.key == key)
            .ok_or_else(|| Error::UnknownEngine(key.to_owned()))
    }

    pub(crate) fn version(&self, workspace: &Workspace) -> Result<String> {
        match self.version {
            Version::Commit => workspace.commit(),
            Version::Crate(name) => workspace.locked_version(name),
            Version::Archive { package, name } => workspace.archive_version(package, name),
            Version::Kernel => crate::machine::kernel(),
        }
    }
}

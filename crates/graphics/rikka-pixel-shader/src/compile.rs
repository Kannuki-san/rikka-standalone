use std::sync::{Arc, LazyLock};

use rikka_image_edit::{Program, ProgramCode};
use rikka_slang::{Compiler, Source};
use rikka_sync::Mutex;

use crate::LIBRARY;
use crate::check::check;
use crate::error::{Error, Result};
use crate::words::{Kind, words};

const ENTRY: &str = "run";
const MODULE: &str = "program";
/// How many numbers come before the parameters; `frame.slang` reads them.
const PLACE: usize = 4;
const KEPT: usize = 64;

const FRAME: &str = include_str!("../shaders/frame.slang");
const PAINTS: &str = include_str!("../shaders/paints.slang");
const SURFACES: &str = include_str!("../shaders/surfaces.slang");
const PLACES: &str = include_str!("../shaders/places.slang");
const COVERS: &str = include_str!("../shaders/covers.slang");

static COMPILER: LazyLock<Result<Compiler, String>> = LazyLock::new(|| {
    Compiler::builder()
        .modules(kernels::SLANG_LIBRARY)
        .module("pixels", LIBRARY)
        .build()
        .map_err(|error| error.to_string())
});

/// Everything compiled lately, by its code and the names of its parameters.
static COMPILED: Shelf<Compiled> = Shelf::new();

static COVERING: Shelf<Arc<[u8]>> = Shelf::new();

struct Shelf<T>(Mutex<Vec<(Written, T)>>);

impl<T: Clone> Shelf<T> {
    const fn new() -> Shelf<T> {
        Shelf(Mutex::new(Vec::new()))
    }

    /// What was made of this code before, or what `make` makes of it now.
    fn get(
        &self,
        code: &str,
        knobs: &[(String, f32)],
        make: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let held = self
            .0
            .lock()
            .iter()
            .find(|(written, _)| written.is(code, knobs))
            .map(|(_, made)| made.clone());
        if let Some(held) = held {
            return Ok(held);
        }
        let made = make()?;
        let mut held = self.0.lock();
        if held.len() == KEPT {
            held.remove(0);
        }
        let written = Written {
            code: code.to_owned(),
            names: knobs.iter().map(|(name, _)| name.clone()).collect(),
        };
        held.push((written, made.clone()));
        Ok(made)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Written {
    code: String,
    names: Vec<String>,
}

impl Written {
    fn is(&self, code: &str, knobs: &[(String, f32)]) -> bool {
        self.code == code && self.names.iter().eq(knobs.iter().map(|(name, _)| name))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Compiled {
    code: Arc<ProgramCode>,
    is_surface: bool,
    is_moving: bool,
}

/// A picture a material is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Map {
    Color,
    /// Tangent-space normals from the height, with green up as glTF and Unity want it.
    Normal,
    Height,
    Roughness,
    Metallic,
    /// Occlusion, roughness and metallic in red, green and blue.
    Packed,
    Emission,
    /// The material under a light, repeated twice each way, to judge it by.
    Lit,
}

impl Map {
    /// Every map a material is written as.
    pub const ALL: [Map; 7] = [
        Map::Color,
        Map::Normal,
        Map::Height,
        Map::Roughness,
        Map::Metallic,
        Map::Packed,
        Map::Emission,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Map::Color => "color",
            Map::Normal => "normal",
            Map::Height => "height",
            Map::Roughness => "roughness",
            Map::Metallic => "metallic",
            Map::Packed => "orm",
            Map::Emission => "emission",
            Map::Lit => "lit",
        }
    }
}

/// A checked and compiled program with the values of its parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct PixelShader {
    compiled: Compiled,
    knobs: Vec<(String, f32)>,
}

impl PixelShader {
    #[must_use]
    pub fn is_surface(&self) -> bool {
        self.compiled.is_surface
    }

    /// Whether it looks at the time, so that it differs from one moment to the next.
    #[must_use]
    pub fn is_moving(&self) -> bool {
        self.compiled.is_moving
    }

    #[must_use]
    pub fn knobs(&self) -> &[(String, f32)] {
        &self.knobs
    }

    /// Turns a parameter without compiling again.
    pub fn set(&mut self, name: &str, value: f32) -> Result<()> {
        let known = || {
            let names: Vec<&str> = self.knobs.iter().map(|(name, _)| name.as_str()).collect();
            match names.is_empty() {
                true => "none".to_owned(),
                false => names.join(", "),
            }
        };
        match self.knobs.iter().position(|(knob, _)| knob == name) {
            Some(at) => {
                self.knobs[at].1 = value;
                Ok(())
            }
            None => Err(Error::UnknownKnob {
                name: name.to_owned(),
                known: known(),
            }),
        }
    }

    #[must_use]
    pub fn program(&self) -> Program {
        let values: Vec<f32> = self.knobs.iter().map(|(_, value)| *value).collect();
        Program::new(Arc::clone(&self.compiled.code)).knobs(values)
    }

    /// The program that draws one map of a material.
    #[must_use]
    pub fn map(&self, map: Map) -> Program {
        self.program().output(map as u32)
    }
}

/// Checks and compiles a program whose parameters it reads as `k.<name>`.
pub fn compile(code: &str, knobs: &[(String, f32)]) -> Result<PixelShader> {
    Ok(PixelShader {
        compiled: COMPILED.get(code, knobs, || checked(code, knobs))?,
        knobs: knobs.to_vec(),
    })
}

/// Checks and compiles a program that covers the surface of a model, `float4 paint(Place p)`, and
/// answers its SPIR-V. `rikka-surface-paint` runs it over the texels of a material.
pub fn compile_cover(code: &str, knobs: &[(String, f32)]) -> Result<Arc<[u8]>> {
    COVERING.get(code, knobs, || {
        allowed(code, knobs)?;
        if !defines(code, "float4", "paint", "Place") {
            return Err(Error::NoCover);
        }
        built(&written(code, knobs, PLACES, COVERS, 0)).map(Into::into)
    })
}

fn allowed(code: &str, knobs: &[(String, f32)]) -> Result<()> {
    check(code)?;
    for (at, (name, _)) in knobs.iter().enumerate() {
        let words = words(name);
        let is_name = matches!(words.as_slice(), [only] if only.kind == Kind::Name);
        let is_taken = knobs[..at].iter().any(|(other, _)| other == name);
        if !is_name || is_taken || check(name).is_err() {
            return Err(Error::BadName(name.clone()));
        }
    }
    Ok(())
}

fn defines(code: &str, kind: &str, function: &str, given: &str) -> bool {
    let expected = [kind, function, "(", given];
    words(code)
        .windows(expected.len())
        .any(|part| part.iter().map(|word| word.text).eq(expected))
}

fn checked(code: &str, knobs: &[(String, f32)]) -> Result<Compiled> {
    allowed(code, knobs)?;
    let is_surface = match (
        defines(code, "Surface", "surface", "Pixel"),
        defines(code, "float4", "paint", "Pixel"),
    ) {
        (true, _) => true,
        (false, true) => false,
        (false, false) => return Err(Error::NoFunction),
    };

    let run = match is_surface {
        true => SURFACES,
        false => PAINTS,
    };
    let source = written(code, knobs, FRAME, run, PLACE);
    let reads_edges = ["edge", "relief", "lit"].map(|name| defines_call(code, name));
    Ok(Compiled {
        code: Arc::new(ProgramCode::new(
            built(&source)?,
            reads_edges.contains(&true),
        )),
        is_surface,
        is_moving: words(code).iter().any(|word| word.text == "time"),
    })
}

fn defines_call(code: &str, function: &str) -> bool {
    words(code)
        .windows(2)
        .any(|part| part[0].text == function && part[1].text == "(")
}

fn written(code: &str, knobs: &[(String, f32)], frame: &str, run: &str, first: usize) -> String {
    let fields: String = knobs
        .iter()
        .map(|(name, _)| format!("    float {name};\n"))
        .collect();
    let read: String = knobs
        .iter()
        .enumerate()
        .map(|(at, (name, _))| format!("    k.{name} = pc.knobs[{}];\n", at + first))
        .collect();
    format!(
        "{frame}\nstruct Knobs {{\n{fields}    float unused;\n}}\nstatic Knobs k;\n\
         void read_knobs() {{\n    k.unused = 0.0;\n{read}}}\n\
         #line 1 \"program\"\n{code}\n#line 1 \"run\"\n{run}"
    )
}

fn built(source: &str) -> Result<Vec<u8>> {
    let compiler = COMPILER
        .as_ref()
        .map_err(|reason| Error::Unavailable(reason.clone()))?;
    let program = compiler
        .compile(&Source::new(MODULE, source).entry(ENTRY))
        .map_err(|error| match error {
            rikka_slang::Error::Compile { diagnostics } => Error::Rejected(diagnostics),
            error => Error::Unavailable(error.to_string()),
        })?;
    let entry = program
        .entry_point(ENTRY)
        .ok_or_else(|| Error::Unavailable("the compiled program is empty".to_owned()))?;
    let spirv = entry.spirv.iter().flat_map(|word| word.to_ne_bytes());
    Ok(spirv.collect())
}

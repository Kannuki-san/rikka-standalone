//! Shader code as the workshops' tools take it: where it stands, its parameters and its seed.

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ade_works::{SHADERS, Works};
use rikka_assist_steps::kind::{integer, object, text};
use rikka_assist_steps::{Field, Fields, Parsed};
use rikka_pixel_shader::PixelShader;

const LONGEST_CODE: usize = 64 * 1024;

/// The fields `ShaderOrder::read` takes.
pub const FIELDS: [Field; 4] = [
    Field::new("code", text),
    Field::new("file", text),
    Field::new("params", object),
    Field::new("seed", integer),
];

/// The functions a program may call, for a guide to show.
#[must_use]
pub fn library() -> &'static str {
    rikka_pixel_shader::LIBRARY.trim()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderSource {
    Code(String),
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShaderOrder {
    pub source: ShaderSource,
    pub params: Vec<(String, f32)>,
    pub seed: u32,
}

/// Code that was checked and compiled.
#[derive(Clone, Debug)]
pub struct Compiled {
    pub code: Arc<str>,
    pub shader: PixelShader,
}

impl ShaderOrder {
    /// Reads the fields of a call that has to give a program.
    pub fn read(fields: &mut Fields) -> Parsed<ShaderOrder> {
        let source = match (fields.text("code")?, fields.path("file")?) {
            (Some(code), None) if code.len() > LONGEST_CODE => {
                return Err(format!("`code` is longer than {LONGEST_CODE} bytes"));
            }
            (Some(code), None) => ShaderSource::Code(code),
            (None, Some(file)) if !file.is_file() => {
                return Err(format!("`file`: there is no file at {}", file.display()));
            }
            (None, Some(file)) => ShaderSource::File(file),
            _ => return Err("give one of `code` or `file`".to_owned()),
        };
        let params = fields
            .object("params")?
            .unwrap_or_default()
            .into_iter()
            .map(|(name, value)| match value.as_f64() {
                Some(number) => Ok((name, number as f32)),
                None => Err(format!("`params`: `{name}` is {value}; give a number")),
            })
            .collect::<Parsed<Vec<(String, f32)>>>()?;
        Ok(ShaderOrder {
            source,
            params,
            seed: fields.count("seed")?.unwrap_or_default(),
        })
    }

    /// Whether a call gives a program, for calls that may as well do without.
    #[must_use]
    pub fn is_in(fields: &Fields) -> bool {
        fields.has("code") || fields.has("file")
    }

    /// The code that was written out in the call, which is worth a file to change it in later.
    #[must_use]
    pub fn written(&self) -> Option<&str> {
        match &self.source {
            ShaderSource::Code(code) => Some(code),
            ShaderSource::File(_) => None,
        }
    }

    fn code(&self) -> Result<Arc<str>, String> {
        match &self.source {
            ShaderSource::Code(code) => Ok(code.as_str().into()),
            ShaderSource::File(file) => fs::read_to_string(file)
                .map(Into::into)
                .map_err(|error| format!("{} cannot be read: {error}", file.display())),
        }
    }

    /// Checks a program that covers the surface of a model, and answers its code.
    pub fn covering(&self) -> Result<Arc<str>, String> {
        let code = self.code()?;
        rikka_pixel_shader::compile_cover(&code, &self.params)
            .map_err(|error| error.to_string())?;
        Ok(code)
    }

    /// Compiles a program for flat pictures, of either kind.
    pub fn compiled(&self) -> Result<Compiled, String> {
        let code = self.code()?;
        let shader =
            rikka_pixel_shader::compile(&code, &self.params).map_err(|error| error.to_string())?;
        Ok(Compiled { code, shader })
    }

    /// Compiles a program that has to give the color of every pixel.
    pub fn painting(&self) -> Result<Compiled, String> {
        let compiled = self.compiled()?;
        match compiled.shader.is_surface() {
            true => Err(
                "`surface` makes a material with the Material tool; this needs `float4 paint(Pixel p)`"
                    .to_owned(),
            ),
            false => Ok(compiled),
        }
    }
}

/// Keeps code in a file of its own beside the working files, and says where. Code that is kept
/// already stays in its file.
pub fn keep(works: &Works, name: &str, code: &str) -> Result<PathBuf, String> {
    let folder = works.place(SHADERS)?;
    let name: String = name
        .chars()
        .map(|one| if one.is_alphanumeric() { one } else { '-' })
        .collect();
    let mut number = 1;
    loop {
        let path = folder.join(match number {
            1 => format!("{name}.slang"),
            _ => format!("{name}-{number}.slang"),
        });
        match kept_at(&path, code) {
            Ok(true) => return Ok(path),
            Ok(false) => number += 1,
            Err(error) => return Err(format!("failed to keep {}: {error}", path.display())),
        }
    }
}

/// Whether the file holds the code now, written there when nothing was.
fn kept_at(path: &Path, code: &str) -> io::Result<bool> {
    match File::create_new(path) {
        Ok(mut file) => file.write_all(code.as_bytes()).map(|()| true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            fs::read(path).map(|held| held == code.as_bytes())
        }
        Err(error) => Err(error),
    }
}

/// Where the code of a call is from now on, in the words of a reply.
#[must_use]
pub fn kept(works: &Works, name: &str, code: &str) -> String {
    match keep(works, name, code) {
        Ok(path) => format!(
            "The shader is in {}; change it there and pass it as `file`.",
            path.display()
        ),
        Err(reason) => reason,
    }
}

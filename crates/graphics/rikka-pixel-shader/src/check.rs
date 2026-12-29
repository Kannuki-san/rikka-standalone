use crate::error::{Error, Result};
use crate::turns::turns;
use crate::words::{Kind, words};

/// What could run without end, reach memory that is not the program's, or leave the language.
const FORBIDDEN: [&str; 30] = [
    "while",
    "do",
    "goto",
    "import",
    "include",
    "extern",
    "export",
    "module",
    "implementing",
    "spirv_asm",
    "asm",
    "Ptr",
    "Ref",
    "uint64_t",
    "int64_t",
    "uintptr_t",
    "intptr_t",
    "reinterpret",
    "register",
    "groupshared",
    "globallycoherent",
    "SamplerState",
    "ParameterBlock",
    "ConstantBuffer",
    "ByteAddressBuffer",
    "RWByteAddressBuffer",
    "StructuredBuffer",
    "RWStructuredBuffer",
    "plane_reads",
    "plane_writes",
];

const FORBIDDEN_STARTS: [&str; 6] = ["__", "vk", "Texture", "RWTexture", "WTexture", "Raytracing"];

pub(crate) fn check(code: &str) -> Result<()> {
    let words = words(code);
    for word in &words {
        let is_forbidden = match word.kind {
            Kind::Name => {
                FORBIDDEN.contains(&word.text)
                    || word.text == "pc"
                    || FORBIDDEN_STARTS
                        .iter()
                        .any(|start| word.text.starts_with(start))
            }
            Kind::Sign => word.text == "#",
            Kind::Number => false,
        };
        if is_forbidden {
            return Err(Error::Forbidden {
                word: word.text.to_owned(),
                line: word.line,
            });
        }
    }
    for part in words.windows(3) {
        if part[0].text == "Surface" && part[1].kind == Kind::Name && part[2].text == ";" {
            return Err(Error::Unset {
                name: part[1].text.to_owned(),
                line: part[1].line,
            });
        }
    }
    turns(&words)
}

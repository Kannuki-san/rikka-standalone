use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::core::{PCSTR, Result};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Source {
    Scenes,
    Legacy,
}

impl Source {
    fn text(self) -> &'static str {
        match self {
            Self::Scenes => include_str!("../shaders/scenes.hlsl"),
            Self::Legacy => include_str!("../shaders/legacy.hlsl"),
        }
    }
}

pub(crate) fn bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

pub(crate) fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    compile_from(Source::Scenes, entry, target)
}

pub(crate) fn compile_from(source: Source, entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let source = source.text();
    const BEST: u32 = 1 << 15;
    let (mut code, mut messages) = (None, None);
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            entry,
            target,
            BEST,
            0,
            &mut code,
            Some(&mut messages),
        )
    };
    if let Some(messages) = &messages {
        eprintln!("{}", String::from_utf8_lossy(bytes(messages)));
    }
    compiled?;
    code.ok_or_else(windows::core::Error::empty)
}

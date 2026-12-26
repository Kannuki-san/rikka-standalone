use std::ffi::{CStr, CString};

use rikka_nt_abi::Plain;
use rikka_nt_graphics::cubin::{self, Failure, Kind, Launch, Made, Runtime, Shader, ShownSurface};
use rikka_nt_kernel::subsystem::{User, Width};

use crate::machine::gpus;
use crate::status::{Answer, Status};
use crate::structures::Version;

impl From<Failure> for Status {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Unsupported => Self::NotSupported,
            Failure::Invalid => Self::InvalidArgument,
            Failure::Failed => Self::Error,
        }
    }
}

fn expect_wide() -> Answer {
    gpus()?;
    if Width::of_process() == Width::Wide {
        Ok(())
    } else {
        Err(Status::NoImplementation)
    }
}

fn text(at: User<u8>) -> Result<Option<CString>, Status> {
    const LONGEST: usize = 0x1000;
    if at.is_null() {
        return Ok(None);
    }
    let mut text = Vec::new();
    for index in 0..LONGEST {
        match at.at(index).read()? {
            0 => break,
            unit => text.push(unit),
        }
    }
    Ok(CString::new(text).ok())
}

macro_rules! requests {
    ($($(#[$note:meta])* $name:ident { $($field:ident: $type:ty,)* })*) => {
        $(
            $(#[$note])*
            #[derive(Clone, Copy, Debug)]
            #[repr(C)]
            pub(crate) struct $name {
                given_len: u64,
                known_len: u64,
                $($field: $type,)*
            }

            unsafe impl Plain for $name {}

            impl Request for $name {
                fn lens(&mut self) -> (u64, &mut u64) {
                    (self.given_len, &mut self.known_len)
                }
            }
        )*
    };
}

trait Request: Plain {
    fn lens(&mut self) -> (u64, &mut u64);

    fn take(at: User<Self>) -> Result<Self, Status> {
        expect_wide()?;
        let mut request = at.read()?;
        let len = size_of::<Self>() as u64;
        let (given, known) = request.lens();
        if given < len {
            return Err(Status::IncompatibleStructVersion);
        }
        *known = len;
        Ok(request)
    }
}

requests! {
    CreateShader {
        device: u64,
        code: u64,
        len: u32,
        block: [u32; 3],
        shared_len: u32,
        padding: u32,
        name: u64,
        flags: u32,
        more_padding: u32,
        shader: u64,
    }
    MergedTexture {
        device: u64,
        image: u64,
        sampler: u64,
        number: u64,
    }
    IndependentDescriptor {
        device: u64,
        kind: u32,
        padding: u32,
        descriptor: u64,
        number: u64,
    }
    MergedView {
        device: u64,
        resource: u64,
        image: [u64; 2],
        sampler: [u64; 2],
        number: u64,
    }
    IndependentView {
        device: u64,
        resource: u64,
        kind: u32,
        padding: u32,
        view: [u64; 2],
        number: u64,
    }
}

pub(crate) fn create_module(_device: u64, code: User<u8>, len: u32, to: User<u64>) -> Answer {
    expect_wide()?;
    let code = code.read_all(len as usize)?;
    Ok(to.write(cubin::create_module(&code)?)?)
}

pub(crate) fn destroy_module(_device: u64, module: u64) -> Answer {
    expect_wide()?;
    cubin::destroy_module(module);
    Ok(())
}

pub(crate) fn create_function(_device: u64, module: u64, name: User<u8>, to: User<u64>) -> Answer {
    expect_wide()?;
    let name = text(name)?.ok_or(Status::InvalidArgument)?;
    Ok(to.write(cubin::create_function(module, &name)?)?)
}

pub(crate) fn destroy_function(_device: u64, function: u64) -> Answer {
    expect_wide()?;
    cubin::destroy_function(function);
    Ok(())
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct Start {
    function: u64,
    grid: [u32; 3],
    block: [u32; 3],
    shared_len: u32,
    padding: u32,
    arguments: u64,
    len: u32,
    end: u32,
}

unsafe impl Plain for Start {}

pub(crate) fn launch_chain(list: u64, starts: User<Start>, count: u32) -> Answer {
    expect_wide()?;
    let launches = starts.read_all(count as usize)?.into_iter().map(|start| {
        let arguments = User::<u8>::new(start.arguments).read_all(start.len as usize)?;
        let Start {
            function,
            grid,
            block,
            shared_len,
            ..
        } = start;
        Ok(Launch::of_function(
            function, grid, block, shared_len, arguments,
        ))
    });
    let launches = launches.collect::<Result<_, Status>>()?;
    Ok(cubin::launch(Runtime::Direct3d12, list, launches)?)
}

fn load(code: User<u8>, len: u32, shader: &Shader<'_>, to: User<u64>) -> Answer {
    let code = code.read_all(len as usize)?;
    let made = cubin::create_shader(&Shader {
        code: &code,
        ..*shader
    })?;
    Ok(to.write(made)?)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_shader(
    _device: u64,
    code: User<u8>,
    len: u32,
    x: u32,
    y: u32,
    z: u32,
    to: User<u64>,
) -> Answer {
    expect_wide()?;
    let shader = Shader {
        code: &[],
        name: None,
        block: [x, y, z],
        shared_len: 0,
        has_long_numbers: false,
    };
    load(code, len, &shader, to)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_named_shader(
    device: u64,
    code: User<u8>,
    len: u32,
    x: u32,
    y: u32,
    z: u32,
    name: User<u8>,
    to: User<u64>,
) -> Answer {
    create_sharing_shader(device, code, len, x, y, z, 0, name, to)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_sharing_shader(
    _device: u64,
    code: User<u8>,
    len: u32,
    x: u32,
    y: u32,
    z: u32,
    shared_len: u32,
    name: User<u8>,
    to: User<u64>,
) -> Answer {
    expect_wide()?;
    let name = text(name)?;
    let shader = Shader {
        code: &[],
        name: name.as_deref().filter(|name| !name.is_empty()),
        block: [x, y, z],
        shared_len,
        has_long_numbers: false,
    };
    load(code, len, &shader, to)
}

pub(crate) fn create_described_shader(at: User<CreateShader>) -> Answer {
    let mut request = CreateShader::take(at)?;
    let name = text(User::new(request.name))?;
    let code = User::<u8>::new(request.code).read_all(request.len as usize)?;
    request.shader = cubin::create_shader(&Shader {
        code: &code,
        name: name.as_deref().filter(|name: &&CStr| !name.is_empty()),
        block: request.block,
        shared_len: request.shared_len,
        has_long_numbers: true,
    })?;
    Ok(at.write(request)?)
}

pub(crate) fn destroy_shader(_device: u64, shader: u64) -> Answer {
    expect_wide()?;
    cubin::destroy_shader(shader);
    Ok(())
}

fn launch(
    runtime: Runtime,
    context: u64,
    shader: u64,
    grid: [u32; 3],
    arguments: User<u8>,
    len: u32,
) -> Answer {
    expect_wide()?;
    let arguments = arguments.read_all(len as usize)?;
    let launch = Launch::of_shader(shader, grid, arguments)?;
    Ok(cubin::launch(runtime, context, vec![launch])?)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_shader(
    list: u64,
    shader: u64,
    x: u32,
    y: u32,
    z: u32,
    arguments: User<u8>,
    len: u32,
) -> Answer {
    launch(Runtime::Direct3d12, list, shader, [x, y, z], arguments, len)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn launch_in_context(
    context: u64,
    shader: u64,
    x: u32,
    y: u32,
    z: u32,
    arguments: User<u8>,
    len: u32,
    _read: u64,
    _read_count: u32,
    _written: u64,
    _written_count: u32,
) -> Answer {
    launch(
        Runtime::Direct3d11,
        context,
        shader,
        [x, y, z],
        arguments,
        len,
    )
}

pub(crate) fn texture_number(_device: u64, image: u64, sampler: u64, to: User<u32>) -> Answer {
    expect_wide()?;
    Ok(to.write(cubin::texture_number(image, sampler)?)?)
}

pub(crate) fn surface_number(_device: u64, surface: u64, to: User<u32>) -> Answer {
    expect_wide()?;
    Ok(to.write(cubin::surface_number(surface)?)?)
}

pub(crate) fn merged_texture(at: User<MergedTexture>) -> Answer {
    let mut request = MergedTexture::take(at)?;
    request.number = cubin::texture_number_of_long(request.image, request.sampler)?;
    Ok(at.write(request)?)
}

fn kind_of(number: u32) -> Result<Kind, Status> {
    match number {
        0 => Ok(Kind::Surface),
        1 => Ok(Kind::Image),
        _ => Err(Status::NotSupported),
    }
}

pub(crate) fn independent_descriptor(at: User<IndependentDescriptor>) -> Answer {
    let mut request = IndependentDescriptor::take(at)?;
    request.number = cubin::independent_number(kind_of(request.kind)?, request.descriptor)?;
    Ok(at.write(request)?)
}

pub(crate) fn capture_surface(_device: u64, to: User<ShownSurface>) -> Answer {
    const VERSIONS: [Version; 2] = [
        Version { number: 1, len: 24 },
        Version { number: 2, len: 32 },
    ];
    expect_wide()?;
    let word = to.cast::<u32>().read()?;
    if !VERSIONS.iter().any(|version| version.word() == word) {
        return Err(Status::IncompatibleStructVersion);
    }
    if word == VERSIONS[1].word() {
        let flags = to.byte_offset(size_of::<ShownSurface>());
        flags.cast::<u64>().write(0)?;
    }
    Ok(cubin::capture_surface(to)?)
}

fn give(made: Made, object: User<u64>, number: User<u32>) -> Answer {
    object.write(made.object)?;
    Ok(number.write(made.number)?)
}

pub(crate) fn create_reading_view(
    device: u64,
    resource: u64,
    description: u64,
    object: User<u64>,
    number: User<u32>,
) -> Answer {
    expect_wide()?;
    let made = cubin::create_reading_view(device, resource, description)?;
    give(made, object, number)
}

pub(crate) fn create_changing_view(
    device: u64,
    resource: u64,
    description: u64,
    object: User<u64>,
    number: User<u32>,
) -> Answer {
    expect_wide()?;
    let made = cubin::create_changing_view(device, resource, description)?;
    give(made, object, number)
}

pub(crate) fn create_sampler(
    device: u64,
    description: u64,
    object: User<u64>,
    number: User<u32>,
) -> Answer {
    expect_wide()?;
    give(cubin::create_sampler(device, description)?, object, number)
}

pub(crate) fn texture_of(_device: u64, image: u32, sampler: u32, to: User<u32>) -> Answer {
    expect_wide()?;
    Ok(to.write(cubin::texture_of(image, sampler)?)?)
}

pub(crate) fn merged_view(at: User<MergedView>) -> Answer {
    let mut request = MergedView::take(at)?;
    let [image, sampler] = [request.image[0], request.sampler[0]];
    let (made, sampler) =
        cubin::create_long_texture(request.device, request.resource, image, sampler)?;
    request.image[1] = made.object;
    request.sampler[1] = sampler;
    request.number = made.number;
    Ok(at.write(request)?)
}

pub(crate) fn independent_view(at: User<IndependentView>) -> Answer {
    let mut request = IndependentView::take(at)?;
    let create = match kind_of(request.kind)? {
        Kind::Surface => cubin::create_long_surface,
        Kind::Image => cubin::create_long_image,
    };
    let made = create(request.device, request.resource, request.view[0])?;
    request.view[1] = made.object;
    request.number = made.number;
    Ok(at.write(request)?)
}

pub(crate) fn resource_place(_device: u64, resource: u64, to: User<u64>) -> Answer {
    expect_wide()?;
    let (start, _) = cubin::place_of(resource)?;
    Ok(to.write(start)?)
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(crate) struct ResourcePlace {
    word: u32,
    padding: u32,
    resource: u64,
    start: u64,
    len: u64,
}

unsafe impl Plain for ResourcePlace {}

pub(crate) fn describe_place(_device: u64, at: User<ResourcePlace>) -> Answer {
    const VERSION: Version = Version { number: 1, len: 32 };
    expect_wide()?;
    let mut asked = at.read()?;
    if asked.word != VERSION.word() {
        return Err(Status::IncompatibleStructVersion);
    }
    (asked.start, asked.len) = cubin::place_of(asked.resource)?;
    Ok(at.write(asked)?)
}

pub(crate) fn takes_other_code(_device: u64, to: User<u8>) -> Answer {
    expect_wide()?;
    Ok(to.write(cubin::version().is_some().into())?)
}

type Capabilities = [u32; 3];

pub(crate) fn capabilities(_device: u64, word: u32, to: User<u32>) -> Answer {
    const CLEARS_FAST: u32 = 1 << 2;
    const VERSIONS: [Version; 2] = [
        Version { number: 1, len: 32 },
        Version { number: 2, len: 64 },
    ];
    gpus()?;
    let version = VERSIONS.iter().find(|version| version.word() == word);
    let len = version.ok_or(Status::IncompatibleStructVersion)?.len;
    let mut words = vec![0; usize::from(len) / size_of::<u32>()];
    if let Some([major, minor]) = cubin::version() {
        let cores = minor << 16 | major;
        let known: Capabilities = [CLEARS_FAST, cores, cores];
        words[..known.len()].copy_from_slice(&known);
    }
    Ok(to.write_all(&words)?)
}

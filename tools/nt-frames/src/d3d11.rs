use windows::Win32::Foundation::{E_NOTIMPL, HMODULE};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT_ALLOW_TEARING, IDXGIFactory2,
    IDXGISwapChain1,
};
use windows::core::{Error, Result, s};

use crate::deferred::{Recorder, Worker};
use crate::shader::{bytes, compile};
use crate::window::Window;
use crate::{
    DRAWS, Drawn, HEIGHT, LAYERS, LAYERS_OF_MATERIAL, PASS_SIDE, PASSES, PICTURE_SIDE, PICTURES,
    Renderer, Scene, WIDTH, picture, rows,
};

const READ_BACK: usize = 4;
const WORKERS: u32 = 4;

type Material = [Option<ID3D11ShaderResourceView>; LAYERS_OF_MATERIAL as usize];

#[derive(Clone)]
pub(crate) struct Shaders {
    pub(crate) vertex: ID3D11VertexShader,
    pub(crate) pixel: ID3D11PixelShader,
}

struct Texture {
    read: Option<ID3D11ShaderResourceView>,
    target: Option<ID3D11RenderTargetView>,
    written: Option<ID3D11UnorderedAccessView>,
}

pub(crate) struct Direct3D11 {
    scene: Scene,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    chain: IDXGISwapChain1,
    drawing: Shaders,
    covering: Shaders,
    layering: Shaders,
    passing: Shaders,
    computing: ID3D11ComputeShader,
    drawn: ID3D11Buffer,
    many: ID3D11Buffer,
    sampler: Option<ID3D11SamplerState>,
    pictures: Vec<Texture>,
    materials: Vec<Material>,
    sides: [Texture; 2],
    read_back: [ID3D11Buffer; READ_BACK],
    copies_seen: u32,
    workers: Vec<Worker>,
}

pub(crate) fn made<T>(make: impl FnOnce(*mut Option<T>) -> Result<()>) -> Result<T> {
    let mut object = None;
    make(&mut object)?;
    object.ok_or_else(Error::empty)
}

pub(crate) fn viewport(width: u32, height: u32) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        Width: width as f32,
        Height: height as f32,
        MaxDepth: 1.0,
        ..Default::default()
    }
}

fn shaders(
    device: &ID3D11Device,
    vertex: windows::core::PCSTR,
    pixel: windows::core::PCSTR,
) -> Result<Shaders> {
    let vertex = compile(vertex, s!("vs_5_0"))?;
    let pixel = compile(pixel, s!("ps_5_0"))?;
    unsafe {
        Ok(Shaders {
            vertex: made(|to| device.CreateVertexShader(bytes(&vertex), None, Some(to)))?,
            pixel: made(|to| device.CreatePixelShader(bytes(&pixel), None, Some(to)))?,
        })
    }
}

fn constants(device: &ID3D11Device, contents: &[u8]) -> Result<ID3D11Buffer> {
    let request = D3D11_BUFFER_DESC {
        ByteWidth: contents.len() as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    let contents = D3D11_SUBRESOURCE_DATA {
        pSysMem: contents.as_ptr().cast(),
        ..Default::default()
    };
    made(|to| unsafe { device.CreateBuffer(&request, Some(&contents), Some(to)) })
}

fn staging(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    let request = D3D11_BUFFER_DESC {
        ByteWidth: size_of::<Drawn>() as u32,
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    made(|to| unsafe { device.CreateBuffer(&request, None, Some(to)) })
}

fn texture(device: &ID3D11Device, side: u32, contents: Option<&[u32]>) -> Result<Texture> {
    let is_target = contents.is_none();
    let mut binding = D3D11_BIND_SHADER_RESOURCE;
    if is_target {
        binding |= D3D11_BIND_RENDER_TARGET | D3D11_BIND_UNORDERED_ACCESS;
    }
    let request = D3D11_TEXTURE2D_DESC {
        Width: side,
        Height: side,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: binding.0 as u32,
        ..Default::default()
    };
    let contents = contents.map(|contents| D3D11_SUBRESOURCE_DATA {
        pSysMem: contents.as_ptr().cast(),
        SysMemPitch: side * 4,
        ..Default::default()
    });
    let contents = contents.as_ref().map(std::ptr::from_ref);
    unsafe {
        let texture: ID3D11Texture2D =
            made(|to| device.CreateTexture2D(&request, contents, Some(to)))?;
        let view = |wanted: bool| wanted.then_some(());
        Ok(Texture {
            read: Some(made(|to| {
                device.CreateShaderResourceView(&texture, None, Some(to))
            })?),
            target: view(is_target)
                .map(|()| made(|to| device.CreateRenderTargetView(&texture, None, Some(to))))
                .transpose()?,
            written: view(is_target)
                .map(|()| made(|to| device.CreateUnorderedAccessView(&texture, None, Some(to))))
                .transpose()?,
        })
    }
}

fn as_bytes<T: Copy>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(std::ptr::from_ref(value).cast(), size_of::<T>()) }
}

impl Direct3D11 {
    pub(crate) fn new(window: &Window, scene: Scene) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                Some(&[D3D_FEATURE_LEVEL_11_1]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device: ID3D11Device = device.ok_or_else(Error::empty)?;
        let context = context.ok_or_else(Error::empty)?;
        let chain = unsafe {
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            factory.CreateSwapChainForHwnd(&device, window.handle, &window.chain(3), None, None)?
        };
        let computing = compile(s!("pass_compute"), s!("cs_5_0"))?;
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let drawing = shaders(&device, s!("draw_vertex"), s!("draw_pixel"))?;
        let sampler = Some(made(|to| unsafe {
            device.CreateSamplerState(&sampler, Some(to))
        })?);
        let pictures = (0..PICTURES)
            .map(|index| texture(&device, PICTURE_SIDE, Some(&picture(index))))
            .collect::<Result<Vec<_>>>()?;
        let share = DRAWS / WORKERS;
        let workers = (0..WORKERS)
            .filter(|_| scene == Scene::Lists)
            .map(|index| {
                let context = made(|to| unsafe { device.CreateDeferredContext(0, Some(to)) })?;
                let recorder = Recorder {
                    context,
                    drawn: constants(&device, as_bytes(&Drawn::new(0, 0)))?,
                    drawing: drawing.clone(),
                    sampler: sampler.clone(),
                    pictures: pictures
                        .iter()
                        .map(|texture| texture.read.clone())
                        .collect(),
                    draws: index * share..(index + 1) * share,
                };
                Ok(Worker::start(recorder))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            scene,
            drawing,
            covering: shaders(&device, s!("draw_vertex"), s!("material_pixel"))?,
            layering: shaders(&device, s!("whole_vertex"), s!("rows_pixel"))?,
            passing: shaders(&device, s!("whole_vertex"), s!("pass_pixel"))?,
            computing: made(|to| unsafe {
                device.CreateComputeShader(bytes(&computing), None, Some(to))
            })?,
            drawn: constants(&device, as_bytes(&Drawn::new(0, 0)))?,
            many: constants(&device, as_bytes(&rows()))?,
            sampler,
            materials: (0..PICTURES as usize)
                .map(|first| {
                    std::array::from_fn(|layer| {
                        pictures[(first + layer) % pictures.len()].read.clone()
                    })
                })
                .collect(),
            pictures,
            sides: [
                texture(&device, PASS_SIDE, None)?,
                texture(&device, PASS_SIDE, None)?,
            ],
            read_back: [
                staging(&device)?,
                staging(&device)?,
                staging(&device)?,
                staging(&device)?,
            ],
            copies_seen: 0,
            workers,
            device,
            context,
            chain,
        })
    }

    fn set(&self, shaders: &Shaders) {
        unsafe {
            self.context.VSSetShader(&shaders.vertex, None);
            self.context.PSSetShader(&shaders.pixel, None);
        }
    }

    fn change(&self, index: u32) {
        const DRAWS_OF_MATERIAL: u32 = 8;
        let context = &self.context;
        if self.scene != Scene::Materials {
            let picture = &self.pictures[(index % PICTURES) as usize];
            unsafe { context.PSSetShaderResources(0, Some(std::slice::from_ref(&picture.read))) };
            return;
        }
        self.set(&self.covering);
        let material = &self.materials[(index / DRAWS_OF_MATERIAL % PICTURES) as usize];
        unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.PSSetSamplers(0, Some(std::slice::from_ref(&self.sampler)));
            context.PSSetShaderResources(1, Some(material));
        }
    }

    fn draws(&self, frame: u32) -> Result<()> {
        let context = &self.context;
        self.set(&self.drawing);
        for index in 0..DRAWS {
            self.change(index);
            unsafe {
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                context.Map(
                    &self.drawn,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )?;
                mapped.pData.cast::<Drawn>().write(Drawn::new(index, frame));
                context.Unmap(&self.drawn, 0);
                context.Draw(4, 0);
            }
        }
        Ok(())
    }

    fn read_back(&self, frame: u32) -> bool {
        let context = &self.context;
        let next = &self.read_back[frame as usize % READ_BACK];
        let last = &self.read_back[(frame as usize + 1) % READ_BACK];
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let flags = D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32;
        unsafe {
            context.CopyResource(next, &self.drawn);
            let done = context.Map(last, 0, D3D11_MAP_READ, flags, Some(&mut mapped));
            if done.is_ok() {
                context.Unmap(last, 0);
            }
            done.is_ok()
        }
    }

    fn passes(&self) {
        let context = &self.context;
        let [drawn, computed] = &self.sides;
        unsafe {
            context.RSSetViewports(Some(&[viewport(PASS_SIDE, PASS_SIDE)]));
            let (draws, computes) = (
                self.scene != Scene::Dispatches,
                self.scene != Scene::Targets,
            );
            for turn in 0..PASSES {
                let [drawn, computed] = if turn % 2 == 0 || draws && computes {
                    [drawn, computed]
                } else {
                    [computed, drawn]
                };
                if draws {
                    context.OMSetRenderTargets(Some(std::slice::from_ref(&drawn.target)), None);
                    context.PSSetShaderResources(0, Some(std::slice::from_ref(&computed.read)));
                    context.Draw(3, 0);
                    context.PSSetShaderResources(0, Some(&[None]));
                    context.OMSetRenderTargets(None, None);
                }
                if computes {
                    context.CSSetShaderResources(0, Some(std::slice::from_ref(&drawn.read)));
                    context.CSSetUnorderedAccessViews(0, 1, Some(&computed.written), None);
                    context.Dispatch(PASS_SIDE / 8, PASS_SIDE / 8, 1);
                    context.CSSetShaderResources(0, Some(&[None]));
                    context.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
                }
            }
            context.RSSetViewports(Some(&[viewport(WIDTH, HEIGHT)]));
        }
    }
}

impl Drop for Direct3D11 {
    fn drop(&mut self) {
        if self.scene == Scene::Readback {
            println!("copies seen at once: {}", self.copies_seen);
        }
    }
}

impl Renderer for Direct3D11 {
    fn draw(&mut self, frame: u32) -> Result<()> {
        let context = &self.context;
        unsafe {
            let back: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            let target = made(|to| self.device.CreateRenderTargetView(&back, None, Some(to)))?;
            context.ClearRenderTargetView(&target, &[0.0, 0.1, 0.2, 1.0]);
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.RSSetViewports(Some(&[viewport(WIDTH, HEIGHT)]));
            let buffers = [Some(self.drawn.clone()), Some(self.many.clone())];
            context.VSSetConstantBuffers(0, Some(&buffers));
            context.PSSetConstantBuffers(0, Some(&buffers));
            context.PSSetSamplers(0, Some(std::slice::from_ref(&self.sampler)));
            match self.scene {
                Scene::Tables => return Err(E_NOTIMPL.into()),
                Scene::Draws | Scene::Materials | Scene::Readback => {
                    context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                    self.draws(frame)?;
                    if self.scene == Scene::Readback {
                        self.copies_seen += u32::from(self.read_back(frame));
                    }
                }
                Scene::Lists => {
                    for worker in &self.workers {
                        worker.ask(frame, target.clone());
                    }
                    for worker in &self.workers {
                        context.ExecuteCommandList(&worker.recorded()?, false);
                    }
                }
                Scene::Rows => {
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    context.Map(&self.many, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
                    mapped.pData.cast::<[[f32; 4]; 64]>().write(rows());
                    context.Unmap(&self.many, 0);
                    context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    self.set(&self.layering);
                    context.DrawInstanced(3, LAYERS, 0, 0);
                }
                Scene::Passes | Scene::Targets | Scene::Dispatches => {
                    context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    self.set(&self.passing);
                    context.CSSetShader(&self.computing, None);
                    self.passes();
                    context.OMSetRenderTargets(Some(&[Some(target)]), None);
                    context
                        .PSSetShaderResources(0, Some(std::slice::from_ref(&self.sides[1].read)));
                    context.Draw(3, 0);
                }
            }
        }
        Ok(())
    }

    fn present(&mut self) -> Result<()> {
        unsafe { self.chain.Present(0, DXGI_PRESENT_ALLOW_TEARING) }.ok()
    }
}

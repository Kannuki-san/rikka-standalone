use windows::Win32::Foundation::{E_NOTIMPL, HANDLE, HWND};
use windows::Win32::Graphics::Direct3D9::*;
use windows::core::{Error, PCSTR, Result, s};

use crate::d3d11::made;
use crate::shader::{Source, bytes, compile_from};
use crate::window::Window;
use crate::{
    DRAWS, Drawn, HEIGHT, LAYERS_OF_MATERIAL, PICTURE_SIDE, PICTURES, Renderer, Scene, WIDTH,
    picture,
};

const CORNERS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
const CORNER_LEN: u32 = size_of::<[f32; 2]>() as u32;

pub(crate) struct Direct3D9 {
    scene: Scene,
    device: IDirect3DDevice9,
    vertex: IDirect3DVertexShader9,
    pixel: IDirect3DPixelShader9,
    layout: IDirect3DVertexDeclaration9,
    corners: IDirect3DVertexBuffer9,
    pictures: Vec<IDirect3DTexture9>,
}

fn device(window: &Window) -> Result<IDirect3DDevice9> {
    let mut request = D3DPRESENT_PARAMETERS {
        BackBufferWidth: WIDTH,
        BackBufferHeight: HEIGHT,
        BackBufferFormat: D3DFMT_X8R8G8B8,
        BackBufferCount: 2,
        SwapEffect: D3DSWAPEFFECT_DISCARD,
        hDeviceWindow: window.handle,
        Windowed: true.into(),
        PresentationInterval: D3DPRESENT_INTERVAL_IMMEDIATE as u32,
        ..Default::default()
    };
    unsafe {
        let factory = Direct3DCreate9(D3D_SDK_VERSION).ok_or_else(Error::empty)?;
        made(|to| {
            factory.CreateDevice(
                D3DADAPTER_DEFAULT,
                D3DDEVTYPE_HAL,
                window.handle,
                D3DCREATE_HARDWARE_VERTEXPROCESSING as u32,
                &raw mut request,
                to,
            )
        })
    }
}

fn texture(device: &IDirect3DDevice9, contents: &[u32]) -> Result<IDirect3DTexture9> {
    let mut place = D3DLOCKED_RECT::default();
    unsafe {
        let texture = made(|to| {
            device.CreateTexture(
                PICTURE_SIDE,
                PICTURE_SIDE,
                1,
                0,
                D3DFMT_A8R8G8B8,
                D3DPOOL_MANAGED,
                to,
                std::ptr::null_mut::<HANDLE>(),
            )
        })?;
        texture.LockRect(0, &mut place, std::ptr::null(), 0)?;
        for (row, texels) in contents.chunks(PICTURE_SIDE as usize).enumerate() {
            let to = place.pBits.byte_add(row * place.Pitch as usize);
            to.cast::<u32>()
                .copy_from_nonoverlapping(texels.as_ptr(), texels.len());
        }
        texture.UnlockRect(0)?;
        Ok(texture)
    }
}

fn corners(device: &IDirect3DDevice9) -> Result<IDirect3DVertexBuffer9> {
    let len = size_of_val(&CORNERS) as u32;
    let mut place = std::ptr::null_mut();
    unsafe {
        let buffer = made(|to| {
            let usage = D3DUSAGE_WRITEONLY as u32;
            let handle = std::ptr::null_mut::<HANDLE>();
            device.CreateVertexBuffer(len, usage, 0, D3DPOOL_MANAGED, to, handle)
        })?;
        buffer.Lock(0, len, &mut place, 0)?;
        place.cast::<[[f32; 2]; 4]>().write(CORNERS);
        buffer.Unlock()?;
        Ok(buffer)
    }
}

impl Direct3D9 {
    pub(crate) fn new(window: &Window, scene: Scene) -> Result<Self> {
        let pixel = match scene {
            Scene::Draws => s!("draw_pixel"),
            Scene::Materials => s!("material_pixel"),
            _ => return Err(E_NOTIMPL.into()),
        };
        let device = device(window)?;
        let code = |entry: PCSTR, target: PCSTR| compile_from(Source::Legacy, entry, target);
        let vertex = code(s!("draw_vertex"), s!("vs_3_0"))?;
        let pixel = code(pixel, s!("ps_3_0"))?;
        let elements = [
            D3DVERTEXELEMENT9 {
                Type: D3DDECLTYPE_FLOAT2.0 as u8,
                Usage: D3DDECLUSAGE_POSITION.0 as u8,
                ..Default::default()
            },
            D3DVERTEXELEMENT9 {
                Stream: 0xff,
                Type: D3DDECLTYPE_UNUSED.0 as u8,
                ..Default::default()
            },
        ];
        unsafe {
            Ok(Self {
                scene,
                vertex: device.CreateVertexShader(bytes(&vertex).as_ptr().cast())?,
                pixel: device.CreatePixelShader(bytes(&pixel).as_ptr().cast())?,
                layout: device.CreateVertexDeclaration(elements.as_ptr())?,
                corners: corners(&device)?,
                pictures: (0..PICTURES)
                    .map(|index| texture(&device, &picture(index)))
                    .collect::<Result<_>>()?,
                device,
            })
        }
    }

    fn change(&self, index: u32) -> Result<()> {
        const DRAWS_OF_MATERIAL: u32 = 8;
        let (first, count) = if self.scene == Scene::Materials {
            (index / DRAWS_OF_MATERIAL, LAYERS_OF_MATERIAL)
        } else {
            (index, 1)
        };
        for layer in 0..count {
            let picture = &self.pictures[((first + layer) % PICTURES) as usize];
            unsafe { self.device.SetTexture(layer, picture)? };
        }
        Ok(())
    }
}

impl Renderer for Direct3D9 {
    fn draw(&mut self, frame: u32) -> Result<()> {
        const BACKGROUND: u32 = 0xff00_1933;
        let device = &self.device;
        unsafe {
            device.Clear(
                0,
                std::ptr::null(),
                D3DCLEAR_TARGET as u32,
                BACKGROUND,
                1.0,
                0,
            )?;
            device.BeginScene()?;
            device.SetVertexDeclaration(&self.layout)?;
            device.SetVertexShader(&self.vertex)?;
            device.SetPixelShader(&self.pixel)?;
            device.SetStreamSource(0, &self.corners, 0, CORNER_LEN)?;
            device.SetRenderState(D3DRS_CULLMODE, D3DCULL_NONE.0 as u32)?;
            device.SetRenderState(D3DRS_ZENABLE, 0)?;
            for index in 0..DRAWS {
                let drawn = Drawn::new(index, frame);
                self.change(index)?;
                device.SetVertexShaderConstantF(0, drawn.place.as_ptr(), 1)?;
                device.SetPixelShaderConstantF(0, drawn.tint.as_ptr(), 1)?;
                device.DrawPrimitive(D3DPT_TRIANGLESTRIP, 0, 2)?;
            }
            device.EndScene()
        }
    }

    fn present(&mut self) -> Result<()> {
        let whole = std::ptr::null();
        unsafe {
            self.device
                .Present(whole, whole, HWND::default(), std::ptr::null())
        }
    }
}

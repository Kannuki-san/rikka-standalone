use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{CloseHandle, E_NOTIMPL, HANDLE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_FEATURE_LEVEL_12_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT_ALLOW_TEARING, IDXGIFactory2,
    IDXGISwapChain3,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::{Error, Interface as _, PCSTR, Result, s};

use crate::shader::{bytes, compile};
use crate::window::Window;
use crate::{
    DRAWS, Drawn, HEIGHT, LAYERS, PASS_SIDE, PASSES, PICTURE_SIDE, PICTURES, Renderer, Scene,
    WIDTH, picture, rows,
};

const FRAMES: usize = 2;
const BACK_BUFFERS: u32 = 3;
const CONSTANTS_LEN: u64 = size_of::<Drawn>() as u64;
const UPLOAD_LEN: u64 = CONSTANTS_LEN * DRAWS as u64;
const TABLE_ROOM: u32 = DRAWS * 2;
const KEPT: u32 = PICTURES + 4;

const _: () = assert!(CONSTANTS_LEN == 256);

mod parameter {
    pub(super) const DRAWN: u32 = 0;
    pub(super) const MANY: u32 = 1;
    pub(super) const TABLE: u32 = 2;
    pub(super) const WRITTEN: u32 = 3;
    pub(super) const COUNT: usize = 4;
}

struct Frame {
    allocator: ID3D12CommandAllocator,
    upload: ID3D12Resource,
    mapped: *mut u8,
    value: u64,
}

struct Heap {
    raw: ID3D12DescriptorHeap,
    step: u32,
}

impl Heap {
    fn new(
        device: &ID3D12Device,
        kind: D3D12_DESCRIPTOR_HEAP_TYPE,
        count: u32,
        flags: D3D12_DESCRIPTOR_HEAP_FLAGS,
    ) -> Result<Self> {
        let request = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: kind,
            NumDescriptors: count,
            Flags: flags,
            NodeMask: 0,
        };
        unsafe {
            Ok(Self {
                raw: device.CreateDescriptorHeap(&request)?,
                step: device.GetDescriptorHandleIncrementSize(kind),
            })
        }
    }

    fn at(&self, index: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        let start = unsafe { self.raw.GetCPUDescriptorHandleForHeapStart() };
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + (index * self.step) as usize,
        }
    }

    fn seen_at(&self, index: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        let start = unsafe { self.raw.GetGPUDescriptorHandleForHeapStart() };
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + u64::from(index * self.step),
        }
    }
}

pub(crate) struct Direct3D12 {
    scene: Scene,
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    chain: IDXGISwapChain3,
    list: ID3D12GraphicsCommandList,
    frames: [Frame; FRAMES],
    fence: ID3D12Fence,
    event: HANDLE,
    value: u64,
    root: ID3D12RootSignature,
    drawing: ID3D12PipelineState,
    layering: ID3D12PipelineState,
    passing: ID3D12PipelineState,
    computing: ID3D12PipelineState,
    shown: Heap,
    kept: Heap,
    targets: Heap,
    backs: Vec<ID3D12Resource>,
    many: ID3D12Resource,
    pictures: Vec<ID3D12Resource>,
    sides: [ID3D12Resource; 2],
}

fn root_signature(device: &ID3D12Device, scene: Scene) -> Result<ID3D12RootSignature> {
    let range = |kind: D3D12_DESCRIPTOR_RANGE_TYPE| D3D12_DESCRIPTOR_RANGE {
        RangeType: kind,
        NumDescriptors: 1,
        ..Default::default()
    };
    let constants = range(D3D12_DESCRIPTOR_RANGE_TYPE_CBV);
    let read = range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV);
    let written = range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV);
    let table = |range: &D3D12_DESCRIPTOR_RANGE| D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: 1,
                pDescriptorRanges: range,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let view = |register: u32| D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: register,
                RegisterSpace: 0,
            },
        },
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
    };
    let parameters: [_; parameter::COUNT] = [
        if scene == Scene::Tables {
            table(&constants)
        } else {
            view(0)
        },
        view(1),
        table(&read),
        table(&written),
    ];
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: f32::MAX,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        ..Default::default()
    };
    let request = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: 1,
        pStaticSamplers: &sampler,
        Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
    };
    let mut blob = None;
    unsafe {
        D3D12SerializeRootSignature(&request, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
        device.CreateRootSignature(0, bytes(&blob.ok_or_else(Error::empty)?))
    }
}

fn graphics(
    device: &ID3D12Device,
    root: &ID3D12RootSignature,
    vertex: PCSTR,
    pixel: PCSTR,
) -> Result<ID3D12PipelineState> {
    let vertex = compile(vertex, s!("vs_5_1"))?;
    let pixel = compile(pixel, s!("ps_5_1"))?;
    let code = |blob: &windows::Win32::Graphics::Direct3D::ID3DBlob| D3D12_SHADER_BYTECODE {
        pShaderBytecode: bytes(blob).as_ptr().cast(),
        BytecodeLength: bytes(blob).len(),
    };
    let mut request = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        VS: code(&vertex),
        PS: code(&pixel),
        SampleMask: u32::MAX,
        RasterizerState: D3D12_RASTERIZER_DESC {
            FillMode: D3D12_FILL_MODE_SOLID,
            CullMode: D3D12_CULL_MODE_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        },
        PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
        NumRenderTargets: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    };
    request.RTVFormats[0] = DXGI_FORMAT_R8G8B8A8_UNORM;
    request.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
    let made = unsafe { device.CreateGraphicsPipelineState(&request) };
    drop(ManuallyDrop::into_inner(request.pRootSignature));
    made
}

fn compute(device: &ID3D12Device, root: &ID3D12RootSignature) -> Result<ID3D12PipelineState> {
    let shader = compile(s!("pass_compute"), s!("cs_5_1"))?;
    let request = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: bytes(&shader).as_ptr().cast(),
            BytecodeLength: bytes(&shader).len(),
        },
        ..Default::default()
    };
    let made = unsafe { device.CreateComputePipelineState(&request) };
    drop(ManuallyDrop::into_inner(request.pRootSignature));
    made
}

fn resource(
    device: &ID3D12Device,
    kind: D3D12_HEAP_TYPE,
    request: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: kind,
        ..Default::default()
    };
    let mut made = None;
    unsafe {
        device.CreateCommittedResource(
            &heap,
            D3D12_HEAP_FLAG_NONE,
            request,
            state,
            None,
            &mut made,
        )?;
    }
    made.ok_or_else(Error::empty)
}

fn upload(device: &ID3D12Device, len: u64) -> Result<(ID3D12Resource, *mut u8)> {
    let request = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: len,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let buffer = resource(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        &request,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let mut mapped = std::ptr::null_mut();
    unsafe { buffer.Map(0, None, Some(&mut mapped))? };
    Ok((buffer, mapped.cast()))
}

fn texture(
    device: &ID3D12Device,
    side: u32,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource> {
    let request = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: side.into(),
        Height: side,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: flags,
        ..Default::default()
    };
    resource(device, D3D12_HEAP_TYPE_DEFAULT, &request, state)
}

impl Direct3D12 {
    pub(crate) fn new(window: &Window, scene: Scene) -> Result<Self> {
        unsafe {
            let mut device = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device)?;
            let device: ID3D12Device = device.ok_or_else(Error::empty)?;
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default())?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let chain = factory
                .CreateSwapChainForHwnd(
                    &queue,
                    window.handle,
                    &window.chain(BACK_BUFFERS),
                    None,
                    None,
                )?
                .cast::<IDXGISwapChain3>()?;
            let frame = || -> Result<Frame> {
                let (buffer, mapped) = upload(&device, UPLOAD_LEN)?;
                Ok(Frame {
                    allocator: device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?,
                    upload: buffer,
                    mapped,
                    value: 0,
                })
            };
            let frames = [frame()?, frame()?];
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &frames[0].allocator,
                None,
            )?;
            let root = root_signature(&device, scene)?;
            let targets = Heap::new(
                &device,
                D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                BACK_BUFFERS + 1,
                D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
            )?;
            let backs = (0..BACK_BUFFERS)
                .map(|index| {
                    let back: ID3D12Resource = chain.GetBuffer(index)?;
                    device.CreateRenderTargetView(&back, None, targets.at(index));
                    Ok(back)
                })
                .collect::<Result<Vec<_>>>()?;
            let (many, mapped) = upload(&device, 1024)?;
            mapped.cast::<[[f32; 4]; 64]>().write(rows());
            let mut made = Self {
                scene,
                drawing: graphics(&device, &root, s!("draw_vertex"), s!("draw_pixel"))?,
                layering: graphics(&device, &root, s!("whole_vertex"), s!("rows_pixel"))?,
                passing: graphics(&device, &root, s!("whole_vertex"), s!("pass_pixel"))?,
                computing: compute(&device, &root)?,
                shown: Heap::new(
                    &device,
                    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    KEPT + TABLE_ROOM * FRAMES as u32,
                    D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                )?,
                kept: Heap::new(
                    &device,
                    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    KEPT,
                    D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                )?,
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
                event: CreateEventW(None, false, false, None)?,
                value: 0,
                pictures: Vec::new(),
                sides: [
                    texture(
                        &device,
                        PASS_SIDE,
                        D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                        D3D12_RESOURCE_STATE_RENDER_TARGET,
                    )?,
                    texture(
                        &device,
                        PASS_SIDE,
                        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                    )?,
                ],
                device,
                queue,
                chain,
                list,
                frames,
                root,
                targets,
                backs,
                many,
            };
            made.fill()?;
            Ok(made)
        }
    }

    fn fill(&mut self) -> Result<()> {
        const ROW_LEN: u32 = PICTURE_SIDE * 4;
        const STEP: u64 = (ROW_LEN * PICTURE_SIDE) as u64;
        const _: () = assert!(ROW_LEN == 256);
        let (from, mapped) = upload(&self.device, STEP * u64::from(PICTURES))?;
        for index in 0..PICTURES {
            let to = texture(
                &self.device,
                PICTURE_SIDE,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            let texels = picture(index);
            let offset = STEP * u64::from(index);
            let source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(from.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: offset,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                            Width: PICTURE_SIDE,
                            Height: PICTURE_SIDE,
                            Depth: 1,
                            RowPitch: ROW_LEN,
                        },
                    },
                },
            };
            let target = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(to.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: 0,
                },
            };
            unsafe {
                let place = mapped.add(offset as usize).cast::<u32>();
                std::ptr::copy_nonoverlapping(texels.as_ptr(), place, texels.len());
                self.list.CopyTextureRegion(&target, 0, 0, 0, &source, None);
                for location in [source, target] {
                    drop(ManuallyDrop::into_inner(location.pResource));
                }
                self.turn(
                    &to,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                );
                for heap in [&self.kept, &self.shown] {
                    self.device
                        .CreateShaderResourceView(&to, None, heap.at(index));
                }
            }
            self.pictures.push(to);
        }
        unsafe {
            for (index, side) in (PICTURES..).zip(&self.sides) {
                self.device
                    .CreateShaderResourceView(side, None, self.shown.at(index));
            }
            let written = self.shown.at(PICTURES + 2);
            self.device
                .CreateUnorderedAccessView(&self.sides[1], None, None, written);
            let side = self.targets.at(BACK_BUFFERS);
            self.device
                .CreateRenderTargetView(&self.sides[0], None, side);
        }
        self.submit()?;
        self.wait_for(self.value)
    }

    fn turn(
        &self,
        resource: &ID3D12Resource,
        before: D3D12_RESOURCE_STATES,
        after: D3D12_RESOURCE_STATES,
    ) {
        let transition = D3D12_RESOURCE_TRANSITION_BARRIER {
            pResource: unsafe { std::mem::transmute_copy(resource) },
            Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            StateBefore: before,
            StateAfter: after,
        };
        let barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(transition),
            },
        };
        unsafe { self.list.ResourceBarrier(&[barrier]) };
    }

    fn submit(&mut self) -> Result<()> {
        unsafe {
            self.list.Close()?;
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>()?)]);
            self.value += 1;
            self.queue.Signal(&self.fence, self.value)
        }
    }

    fn wait_for(&self, value: u64) -> Result<()> {
        unsafe {
            if self.fence.GetCompletedValue() < value {
                self.fence.SetEventOnCompletion(value, self.event)?;
                WaitForSingleObject(self.event, INFINITE);
            }
        }
        Ok(())
    }

    fn view(&self, width: u32, height: u32) {
        let viewport = D3D12_VIEWPORT {
            Width: width as f32,
            Height: height as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        let area = RECT {
            right: width as i32,
            bottom: height as i32,
            ..Default::default()
        };
        unsafe {
            self.list.RSSetViewports(&[viewport]);
            self.list.RSSetScissorRects(&[area]);
        }
    }

    fn aim(&self, target: u32) {
        let target = self.targets.at(target);
        unsafe {
            self.list.OMSetRenderTargets(1, Some(&target), false, None);
        }
    }

    fn draws(&self, turn: usize, frame: u32) {
        const KIND: D3D12_DESCRIPTOR_HEAP_TYPE = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
        let Frame { upload, mapped, .. } = &self.frames[turn];
        let address = unsafe { upload.GetGPUVirtualAddress() };
        let start = KEPT + TABLE_ROOM * turn as u32;
        for index in 0..DRAWS {
            let offset = CONSTANTS_LEN * u64::from(index);
            let place = start + index * 2;
            unsafe {
                mapped
                    .add(offset as usize)
                    .cast::<Drawn>()
                    .write(Drawn::new(index, frame));
                self.device.CopyDescriptorsSimple(
                    1,
                    self.shown.at(place),
                    self.kept.at(index % PICTURES),
                    KIND,
                );
                if self.scene == Scene::Tables {
                    let view = D3D12_CONSTANT_BUFFER_VIEW_DESC {
                        BufferLocation: address + offset,
                        SizeInBytes: CONSTANTS_LEN as u32,
                    };
                    self.device
                        .CreateConstantBufferView(Some(&view), self.shown.at(place + 1));
                    self.list.SetGraphicsRootDescriptorTable(
                        parameter::DRAWN,
                        self.shown.seen_at(place + 1),
                    );
                } else {
                    self.list
                        .SetGraphicsRootConstantBufferView(parameter::DRAWN, address + offset);
                }
                self.list
                    .SetGraphicsRootDescriptorTable(parameter::TABLE, self.shown.seen_at(place));
                self.list.DrawInstanced(4, 1, 0, 0);
            }
        }
    }

    fn passes(&self) {
        let list = &self.list;
        let [drawn, computed] = &self.sides;
        self.view(PASS_SIDE, PASS_SIDE);
        for _ in 0..PASSES {
            self.aim(BACK_BUFFERS);
            unsafe {
                list.SetPipelineState(&self.passing);
                list.SetGraphicsRootDescriptorTable(
                    parameter::TABLE,
                    self.shown.seen_at(PICTURES + 1),
                );
                list.DrawInstanced(3, 1, 0, 0);
            }
            self.turn(
                drawn,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            );
            self.turn(
                computed,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            unsafe {
                list.SetPipelineState(&self.computing);
                list.SetComputeRootDescriptorTable(parameter::TABLE, self.shown.seen_at(PICTURES));
                list.SetComputeRootDescriptorTable(
                    parameter::WRITTEN,
                    self.shown.seen_at(PICTURES + 2),
                );
                list.Dispatch(PASS_SIDE / 8, PASS_SIDE / 8, 1);
            }
            self.turn(
                drawn,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
            self.turn(
                computed,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            );
        }
        self.view(WIDTH, HEIGHT);
    }
}

impl Renderer for Direct3D12 {
    fn draw(&mut self, frame: u32) -> Result<()> {
        let turn = frame as usize % FRAMES;
        self.wait_for(self.frames[turn].value)?;
        let back = unsafe { self.chain.GetCurrentBackBufferIndex() };
        let list = &self.list;
        unsafe {
            self.frames[turn].allocator.Reset()?;
            list.Reset(&self.frames[turn].allocator, None)?;
            self.turn(
                &self.backs[back as usize],
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
            list.SetDescriptorHeaps(&[Some(self.shown.raw.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.SetComputeRootSignature(&self.root);
            list.SetGraphicsRootConstantBufferView(
                parameter::MANY,
                self.many.GetGPUVirtualAddress(),
            );
            self.view(WIDTH, HEIGHT);
            list.ClearRenderTargetView(self.targets.at(back), &[0.0, 0.1, 0.2, 1.0], None);
            self.aim(back);
            match self.scene {
                Scene::Draws | Scene::Tables => {
                    list.SetPipelineState(&self.drawing);
                    list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                    self.draws(turn, frame);
                }
                Scene::Rows => {
                    list.SetPipelineState(&self.layering);
                    list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    list.DrawInstanced(3, LAYERS, 0, 0);
                }
                Scene::Passes => {
                    list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    self.passes();
                    self.aim(back);
                    list.SetPipelineState(&self.passing);
                    list.SetGraphicsRootDescriptorTable(
                        parameter::TABLE,
                        self.shown.seen_at(PICTURES + 1),
                    );
                    list.DrawInstanced(3, 1, 0, 0);
                }
                _ => return Err(E_NOTIMPL.into()),
            }
            self.turn(
                &self.backs[back as usize],
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            );
        }
        self.submit()?;
        self.frames[turn].value = self.value;
        Ok(())
    }

    fn present(&mut self) -> Result<()> {
        unsafe { self.chain.Present(0, DXGI_PRESENT_ALLOW_TEARING) }.ok()
    }
}

impl Drop for Direct3D12 {
    fn drop(&mut self) {
        if let Err(error) = self.wait_for(self.value) {
            eprintln!("{error}");
        }
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

use std::ops::Range;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, ID3D11Buffer, ID3D11CommandList,
    ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
};
use windows::core::Result;

use crate::d3d11::{Shaders, made, viewport};
use crate::{Drawn, HEIGHT, WIDTH};

struct Free<T>(T);

unsafe impl<T> Send for Free<T> {}

impl<T> Free<T> {
    fn into_inner(self) -> T {
        self.0
    }
}

pub(crate) struct Recorder {
    pub(crate) context: ID3D11DeviceContext,
    pub(crate) drawn: ID3D11Buffer,
    pub(crate) drawing: Shaders,
    pub(crate) sampler: Option<ID3D11SamplerState>,
    pub(crate) pictures: Vec<Option<ID3D11ShaderResourceView>>,
    pub(crate) draws: Range<u32>,
}

impl Recorder {
    fn record(&self, frame: u32, target: ID3D11RenderTargetView) -> Result<ID3D11CommandList> {
        let context = &self.context;
        let constants = &[Some(self.drawn.clone())];
        unsafe {
            context.OMSetRenderTargets(Some(&[Some(target)]), None);
            context.RSSetViewports(Some(&[viewport(WIDTH, HEIGHT)]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(&self.drawing.vertex, None);
            context.PSSetShader(&self.drawing.pixel, None);
            context.VSSetConstantBuffers(0, Some(constants));
            context.PSSetConstantBuffers(0, Some(constants));
            context.PSSetSamplers(0, Some(std::slice::from_ref(&self.sampler)));
            for index in self.draws.clone() {
                let picture = &self.pictures[index as usize % self.pictures.len()];
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                let to = Some(&raw mut mapped);
                context.Map(&self.drawn, 0, D3D11_MAP_WRITE_DISCARD, 0, to)?;
                mapped.pData.cast::<Drawn>().write(Drawn::new(index, frame));
                context.Unmap(&self.drawn, 0);
                context.PSSetShaderResources(0, Some(std::slice::from_ref(picture)));
                context.Draw(4, 0);
            }
            made(|to| context.FinishCommandList(false, Some(to)))
        }
    }
}

pub(crate) struct Worker {
    asks: Sender<(u32, Free<ID3D11RenderTargetView>)>,
    lists: Receiver<Result<Free<ID3D11CommandList>>>,
}

impl Worker {
    pub(crate) fn start(recorder: Recorder) -> Self {
        let (asks, asked) = channel::<(u32, Free<ID3D11RenderTargetView>)>();
        let (to, lists) = channel();
        let recorder = Free(recorder);
        std::thread::spawn(move || {
            let recorder = recorder.into_inner();
            for (frame, target) in asked {
                let list = recorder.record(frame, target.into_inner()).map(Free);
                if to.send(list).is_err() {
                    return;
                }
            }
        });
        Self { asks, lists }
    }

    pub(crate) fn ask(&self, frame: u32, target: ID3D11RenderTargetView) {
        let _ = self.asks.send((frame, Free(target)));
    }

    pub(crate) fn recorded(&self) -> Result<ID3D11CommandList> {
        let list = self.lists.recv().map_err(|_| E_FAIL)?;
        list.map(Free::into_inner)
    }
}

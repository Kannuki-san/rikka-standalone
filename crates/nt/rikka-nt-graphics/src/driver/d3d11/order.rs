use rikka_nt_kernel::subsystem::Captured::{Contents, Few, Null, Object, Objects, Word, Words};
use rikka_nt_kernel::subsystem::Order;

pub(super) fn order(name: &str) -> Order {
    const NAMED_BY_COUNT: usize = 2;
    let captured: &[_] = match name {
        "VsSetShader" | "HsSetShader" | "DsSetShader" | "GsSetShader" | "PsSetShader"
        | "CsSetShader" | "IaSetInputLayout" | "SetRasterizerState" | "GenMips" => &[Object],
        "VsSetShaderResources"
        | "HsSetShaderResources"
        | "DsSetShaderResources"
        | "GsSetShaderResources"
        | "PsSetShaderResources"
        | "CsSetShaderResources"
        | "VsSetSamplers"
        | "HsSetSamplers"
        | "DsSetSamplers"
        | "GsSetSamplers"
        | "PsSetSamplers"
        | "CsSetSamplers" => &[
            Word,
            Word,
            Objects {
                count: NAMED_BY_COUNT,
            },
        ],
        "VsSetConstantBuffers"
        | "HsSetConstantBuffers"
        | "DsSetConstantBuffers"
        | "GsSetConstantBuffers"
        | "PsSetConstantBuffers"
        | "CsSetConstantBuffers" => &[
            Word,
            Word,
            Objects {
                count: NAMED_BY_COUNT,
            },
            Words {
                count: NAMED_BY_COUNT,
                each: 1,
            },
            Words {
                count: NAMED_BY_COUNT,
                each: 1,
            },
        ],
        "IaSetVertexBuffers" => &[
            Word,
            Word,
            Objects {
                count: NAMED_BY_COUNT,
            },
            Words {
                count: NAMED_BY_COUNT,
                each: 1,
            },
            Words {
                count: NAMED_BY_COUNT,
                each: 1,
            },
        ],
        "IaSetIndexBuffer" => &[Object, Word, Word],
        "IaSetTopology" => &[Word],
        "SetRenderTargets" => &[
            Objects { count: 2 },
            Word,
            Word,
            Object,
            Objects { count: 8 },
            Words { count: 8, each: 1 },
            Word,
            Word,
            Word,
            Word,
        ],
        "SetViewports" => &[Word, Word, Words { count: 1, each: 6 }],
        "SetScissorRects" => &[Word, Word, Words { count: 1, each: 4 }],
        "SetBlendState" => &[Object, Few(4), Word],
        "SetDepthStencilState" => &[Object, Word],
        "ClearRenderTargetView" => &[Object, Few(4)],
        "ClearDepthStencilView" => &[Object, Word, Word, Word],
        "Draw" => &[Word, Word],
        "DrawIndexed" | "Dispatch" => &[Word, Word, Word],
        "DrawInstanced" => &[Word, Word, Word, Word],
        "DrawIndexedInstanced" => &[Word, Word, Word, Word, Word],
        "DefaultConstantBufferUpdateSubresourceUP" => {
            &[Object, Word, Null, Contents { object: 1 }, Word, Word, Word]
        }
        "ShaderResourceViewReadAfterWriteHazard" => &[Word, Word],
        "ResourceReadAfterWriteHazard" => &[Word],
        name if is_free(name) => return Order::Free,
        _ => return Order::Settles,
    };
    Order::Waits(captured)
}

fn is_free(name: &str) -> bool {
    const BEGINNINGS: [&str; 5] = ["Calc", "Check", "Create", "Destroy", "Relocate"];
    name != "DestroyDevice"
        && BEGINNINGS
            .iter()
            .any(|beginning| name.starts_with(beginning))
}

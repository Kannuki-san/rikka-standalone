use rikka_nt_kernel::subsystem::Captured::{Few, Rows, Word};
use rikka_nt_kernel::subsystem::Order;

pub(super) fn order(name: &str) -> Order {
    let captured: &[_] = match name {
        "SetRenderState" | "UpdateWInfo" | "SetStreamSourceFreq" | "SetZRange" => &[Few(2)],
        "SetTextureStageState" | "SetRenderTarget" | "Rename" => &[Few(3)],
        "SetViewport" | "SetScissorRect" => &[Few(4)],
        "SetClipPlane" => &[Few(5)],
        "SetDepthStencil" => &[Few(1)],
        "SetTexture" => &[Word, Word],
        "SetPixelShader" | "SetVertexShaderFunc" | "SetVertexShaderDecl" => &[Word],
        "SetPixelShaderConst"
        | "SetVertexShaderConst"
        | "SetPixelShaderConstI"
        | "SetVertexShaderConstI" => &[
            Few(2),
            Rows {
                request: 1,
                each: 4,
            },
        ],
        "SetPixelShaderConstB" | "SetVertexShaderConstB" => &[
            Few(2),
            Rows {
                request: 1,
                each: 1,
            },
        ],
        "SetIndices" => return Order::WaitsIfAllowed(&[Few(2)]),
        "SetStreamSource" => return Order::WaitsIfAllowed(&[Few(4)]),
        "DrawPrimitive" => return Order::WaitsIfAllowed(&[Few(3), Word]),
        "DrawIndexedPrimitive" => return Order::WaitsIfAllowed(&[Few(6)]),
        "LockAsync" | "UnlockAsync" => return Order::Free,
        _ => return Order::Settles,
    };
    Order::Waits(captured)
}

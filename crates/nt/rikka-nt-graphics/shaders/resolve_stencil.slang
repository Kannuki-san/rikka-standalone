import samples;

[[vk::push_constant]] ConstantBuffer<Push> pc;
[[vk::binding(0, 0)]] Texture2DMSArray<uint4> from;

[shader("fragment")]
uint fragment(float4 position : SV_Position) : SV_StencilRef {
    return outermost(from, pc, position).x;
}

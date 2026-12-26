import samples;

[[vk::push_constant]] ConstantBuffer<Push> pc;
[[vk::binding(0, 0)]] Texture2DMSArray<uint4> from;

[shader("fragment")]
uint4 fragment(float4 position : SV_Position) : SV_Target {
    return outermost(from, pc, position);
}

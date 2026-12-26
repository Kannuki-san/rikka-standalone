import samples;

[[vk::push_constant]] ConstantBuffer<Push> pc;
[[vk::binding(0, 0)]] Texture2DMSArray<float4> from;

[shader("fragment")]
float fragment(float4 position : SV_Position) : SV_Depth {
    return joined(from, pc, position).x;
}

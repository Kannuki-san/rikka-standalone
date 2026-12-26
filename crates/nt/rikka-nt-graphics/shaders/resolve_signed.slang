import samples;

[[vk::push_constant]] ConstantBuffer<Push> pc;
[[vk::binding(0, 0)]] Texture2DMSArray<int4> from;

[shader("fragment")]
int4 fragment(float4 position : SV_Position) : SV_Target {
    return outermost(from, pc, position);
}

import samples;

[[vk::push_constant]] ConstantBuffer<Push> pc;
[[vk::binding(0, 0)]] Texture2DMSArray<float4> from;

[shader("vertex")]
float4 vertex(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2(corner << 1 & 2, corner & 2);
    return float4(at * 2 - 1, 0, 1);
}

[shader("fragment")]
float4 fragment(float4 position : SV_Position) : SV_Target {
    return joined(from, pc, position);
}

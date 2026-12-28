module copies;

public struct Region {
    public uint2 origin;
    public uint2 extent;
    public uint start;
    public uint row_blocks;
    public uint layer_blocks;
    public uint first_layer;
}

[[vk::binding(0, 0)]] StructuredBuffer<uint> source;
[[vk::binding(1, 0)]] [format("unknown")] RWTexture2DArray<float4> target;
[[vk::binding(2, 0)]] public ConstantBuffer<Region> region;

public uint word_of(uint3 block, uint words, uint at) {
    uint number = block.z * region.layer_blocks + block.y * region.row_blocks + block.x;
    return source[region.start + number * words + at];
}

public bool is_outside(uint3 block, uint2 size) {
    return any(block.xy * size >= region.extent);
}

public void store(uint3 block, uint2 size, uint2 texel, float4 color) {
    uint2 at = block.xy * size + texel;
    if (all(at < region.extent))
        target[uint3(region.origin + at, region.first_layer + block.z)] = color;
}

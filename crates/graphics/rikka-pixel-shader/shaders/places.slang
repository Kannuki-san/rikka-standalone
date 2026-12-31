import pixels;

struct Texel {
    float3 position;
    float openness;
    float3 normal;
    float curvature;
    float2 uv;
    uint regions;
    uint seen;
}

struct Place {
    float3 at;
    float3 normal;
    float2 uv;
    float openness;
    float curvature;
    uint seed;
}

struct Push {
    Texel* texels;
    float4* colors;
    float* knobs;
    uint count;
    uint stride;
    uint seed;
    uint pad;
}

[[vk::push_constant]] ConstantBuffer<Push> pc;

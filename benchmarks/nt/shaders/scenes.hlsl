cbuffer Drawn : register(b0)
{
    float4 place;
    float4 tint;
    float4 beyond[14];
};

cbuffer Many : register(b1)
{
    float4 rows[64];
};

Texture2D<float4> picture : register(t0);
Texture2D<float4> material[12] : register(t1);
RWTexture2D<float4> written : register(u0);
SamplerState smooth_sampler : register(s0);

struct Fragment
{
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
};

Fragment draw_vertex(uint vertex : SV_VertexID)
{
    Fragment fragment;
    fragment.uv = float2(vertex & 1, vertex >> 1);
    fragment.position = float4(place.xy + float2(fragment.uv.x, 1 - fragment.uv.y) * place.zw, 0.5, 1);
    return fragment;
}

float4 draw_pixel(Fragment fragment) : SV_Target
{
    return picture.Sample(smooth_sampler, fragment.uv) * tint + beyond[3];
}

float4 material_pixel(Fragment fragment) : SV_Target
{
    float4 sum = 0;
    [unroll]
    for (uint layer = 0; layer < 12; layer++)
        sum += material[layer].Sample(smooth_sampler, fragment.uv);
    return sum / 12 * tint + beyond[3];
}

Fragment whole_vertex(uint vertex : SV_VertexID)
{
    Fragment fragment;
    fragment.uv = float2((vertex << 1) & 2, vertex & 2);
    fragment.position = float4(fragment.uv * float2(2, -2) + float2(-1, 1), 0.5, 1);
    return fragment;
}

float4 rows_pixel(Fragment fragment) : SV_Target
{
    float4 sum = 0;
    [unroll]
    for (uint row = 0; row < 64; row++)
        sum += rows[row] * frac(fragment.uv.xyxy * row + sum.yzwx);
    return sum;
}

float4 pass_pixel(Fragment fragment) : SV_Target
{
    return picture.Sample(smooth_sampler, fragment.uv) * 0.5 + 0.25;
}

[numthreads(8, 8, 1)]
void pass_compute(uint3 at : SV_DispatchThreadID)
{
    written[at.xy] = picture[at.xy] * 0.5 + 0.125;
}

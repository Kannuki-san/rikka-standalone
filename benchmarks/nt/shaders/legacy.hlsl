float4 place : register(c0);
float4 tint : register(c0);
sampler2D pictures[12] : register(s0);

struct Fragment
{
    float4 position : POSITION;
    float2 uv : TEXCOORD0;
};

Fragment draw_vertex(float2 corner : POSITION)
{
    Fragment fragment;
    fragment.uv = corner;
    fragment.position = float4(place.xy + float2(corner.x, 1 - corner.y) * place.zw, 0.5, 1);
    return fragment;
}

float4 draw_pixel(float2 uv : TEXCOORD0) : COLOR
{
    return tex2D(pictures[0], uv) * tint;
}

float4 material_pixel(float2 uv : TEXCOORD0) : COLOR
{
    float4 sum = 0;
    [unroll]
    for (int layer = 0; layer < 12; layer++)
        sum += tex2D(pictures[layer], uv);
    return sum / 12 * tint;
}

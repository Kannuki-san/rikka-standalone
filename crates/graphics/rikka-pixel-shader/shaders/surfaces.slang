static const uint MAP_COLOR = 0u;
static const uint MAP_NORMAL = 1u;
static const uint MAP_HEIGHT = 2u;
static const uint MAP_ROUGHNESS = 3u;
static const uint MAP_METALLIC = 4u;
static const uint MAP_PACKED = 5u;
static const uint MAP_LIT = 7u;

float height_at(float2 at) {
    float2 size = pixel_at(at).size;
    return surface(pixel_at(at - size * floor(at / size))).height;
}

float3 normal_at(float2 at, float step) {
    float across = height_at(at + float2(step, 0.0)) - height_at(at - float2(step, 0.0));
    float down = height_at(at + float2(0.0, step)) - height_at(at - float2(0.0, step));
    return normalize(float3(-across, down, 2.0 * step));
}

float4 shone_on(float2 at) {
    float2 size = pixel_at(at).size;
    float2 place = at * 2.0;
    place -= size * floor(place / size);
    Surface s = surface(pixel_at(place));
    float3 n = normal_at(place, 2.0 / pc.scale);
    float3 light = normalize(float3(-0.55, 0.65, 0.75));
    float3 halfway = normalize(light + float3(0.0, 0.0, 1.0));
    float facing = max(dot(n, light), 0.0);
    float rough = clamp(s.roughness, 0.05, 1.0);
    float a2 = rough * rough * rough * rough;
    float nh = max(dot(n, halfway), 0.0);
    float spread = nh * nh * (a2 - 1.0) + 1.0;
    float shine = a2 / (3.14159265 * spread * spread) * 0.25;
    float3 albedo = pow(max(s.color, 0.0), float3(2.2));
    float3 mirror = lerp(float3(0.04), albedo, s.metallic);
    float3 color = albedo * (1.0 - s.metallic * 0.8) * (facing * 1.1 + 0.28 * s.occlusion);
    color += mirror * min(shine, 8.0) * facing + mirror * 0.25 * s.occlusion;
    color += pow(max(s.emission, 0.0), float3(2.2));
    return float4(pow(clamp(color, 0.0, 1.0), float3(1.0 / 2.2)), 1.0);
}

float4 mapped(float2 at) {
    if (pc.head.mode == MAP_NORMAL) {
        return float4(normal_at(at, 1.0 / pc.scale) * 0.5 + 0.5, 1.0);
    }
    if (pc.head.mode == MAP_LIT) {
        return shone_on(at);
    }
    Surface s = surface(pixel_at(at));
    if (pc.head.mode == MAP_COLOR) {
        return float4(s.color, s.alpha);
    }
    if (pc.head.mode == MAP_HEIGHT) {
        return float4(float3(0.5 + s.height / s.depth), 1.0);
    }
    if (pc.head.mode == MAP_ROUGHNESS) {
        return float4(float3(s.roughness), 1.0);
    }
    if (pc.head.mode == MAP_METALLIC) {
        return float4(float3(s.metallic), 1.0);
    }
    if (pc.head.mode == MAP_PACKED) {
        return float4(s.occlusion, s.roughness, s.metallic, 1.0);
    }
    return float4(s.emission, 1.0);
}

[shader("compute")]
[numthreads(16, 16, 1)]
void run(uint3 id : SV_DispatchThreadID) {
    int2 pixel = pc.head.pixel(id);
    if (!pc.head.dst.contains(pixel)) {
        return;
    }
    read_knobs();
    float4 color = mapped((float2(pixel) + 0.5) / pc.scale);
    bool4 broken = isnan(color) || isinf(color);
    color = any(broken) ? float4(0.0) : color;
    pc.head.dst.store(pixel, clamp(color, 0.0, 1.0));
}

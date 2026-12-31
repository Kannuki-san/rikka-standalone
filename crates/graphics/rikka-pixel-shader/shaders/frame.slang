import plane;
import pixels;

struct Push {
    Head head;
    Plane edges;
    float* knobs;
    float scale;
    float time;
    uint seed;
    uint pad;
}

[[vk::push_constant]] ConstantBuffer<Push> pc;

// The first four numbers say where the painted part lies: its corner and its size.
float2 corner() {
    return float2(pc.knobs[0], pc.knobs[1]);
}

Pixel pixel_at(float2 at) {
    Pixel p;
    p.size = float2(pc.knobs[2], pc.knobs[3]);
    p.at = at - corner();
    p.uv = p.at / p.size;
    p.time = pc.time;
    p.seed = pc.seed;
    p.layer = pc.head.src.load(int2(floor(at * pc.scale)));
    return p;
}

float4 layer(float2 at) {
    return pc.head.src.bilinear((at + corner()) * pc.scale);
}

float edge(float2 at) {
    float2 place = (at + corner()) * pc.scale;
    place = clamp(place, float2(0.5), float2(pc.head.src.size()) - 0.5);
    float4 nearest = pc.edges.load(int2(floor(place)));
    if (nearest.w <= 0.0) {
        return 1e6;
    }
    return max(distance(place, nearest.xy) + 0.5 - nearest.z, 0.0) / pc.scale;
}

float dome(float2 at, float depth) {
    float t = clamp(edge(at) / depth, 0.0, 1.0);
    return sqrt(max(1.0 - (1.0 - t) * (1.0 - t), 0.0)) * depth;
}

float3 relief(float2 at, float depth) {
    float2 slope = float2(0.0);
    float weight = 0.0;
    for (int ring = 0; ring < 4; ring++) {
        float reach = max(depth * (0.15 + 0.2 * float(ring)), 1.0);
        float share = 1.0 - 0.2 * float(ring);
        for (int i = 0; i < 12; i++) {
            float2 toward = turned(float2(1.0, 0.0), (float(i) + 0.5 * float(ring)) * 0.52359878);
            slope += toward * dome(at + toward * reach, depth) * share / reach;
        }
        weight += 6.0 * share;
    }
    return normalize(float3(-slope / weight, 1.0));
}

float lit(float2 at, float depth, float3 light) {
    return dot(relief(at, depth), normalize(light));
}

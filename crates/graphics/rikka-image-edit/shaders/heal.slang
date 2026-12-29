import plane;

struct Push {
    Head head;
    Plane coarse;
}

[[vk::push_constant]] ConstantBuffer<Push> pc;

static const uint GATHER = 0u;
static const uint SPREAD = 1u;

float4 gathered(int2 pixel) {
    float4 sum = float4(0.0);
    for (int index = 0; index < 4; index++) {
        int2 tap = pixel * 2 + int2(index & 1, index >> 1);
        if (pc.head.src.contains(tap)) {
            sum += pc.head.src.load(tap);
        }
    }
    return sum.a > 1.0 ? sum / sum.a : sum;
}

float4 spread(int2 pixel) {
    float4 known = pc.head.src.load(pixel);
    float4 around = pc.coarse.bilinear((float2(pixel) + 0.5) * 0.5);
    return known + around * (1.0 - clamp(known.a, 0.0, 1.0));
}

[shader("compute")]
[numthreads(16, 16, 1)]
void heal(uint3 id : SV_DispatchThreadID) {
    int2 pixel = pc.head.pixel(id);
    if (!pc.head.dst.contains(pixel)) {
        return;
    }
    pc.head.dst.store(pixel, pc.head.mode == GATHER ? gathered(pixel) : spread(pixel));
}

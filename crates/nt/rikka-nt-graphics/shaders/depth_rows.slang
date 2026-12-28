static const uint TO_REAL = 0;
static const float STEPS = 16777216.0;
static const uint MASK = 0xffffff;

struct Push {
    uint *from;
    uint *to;
    uint2 size;
    uint2 row_lens;
    uint way;
};

[[vk::push_constant]] ConstantBuffer<Push> pc;

[shader("compute")]
[numthreads(32, 8, 1)]
void main(uint3 thread : SV_DispatchThreadID) {
    if (any(thread.xy >= pc.size)) {
        return;
    }
    uint2 starts = thread.y * pc.row_lens;
    uint word = pc.from[starts.x + thread.x];
    if (pc.way == TO_REAL) {
        // Dividing by STEPS - 1 as the first terms of its series, which rounds once.
        precise float share = float(word & MASK) / STEPS;
        precise float real = share + share / STEPS;
        word = asuint(real);
    } else {
        precise float real = saturate(asfloat(word));
        precise float steps = real * STEPS - real;
        word = min(uint(round(steps)), MASK);
    }
    pc.to[starts.y + thread.x] = word;
}

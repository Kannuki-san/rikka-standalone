struct Push {
    uint2 *counts;
    uint2 *answers;
    uint count;
};

[[vk::push_constant]] ConstantBuffer<Push> pc;

[shader("compute")]
[numthreads(64, 1, 1)]
void main(uint3 thread : SV_DispatchThreadID) {
    if (thread.x < pc.count) {
        bool any_passed = any(pc.counts[thread.x] != 0);
        pc.answers[thread.x] = uint2(any_passed ? 1 : 0, 0);
    }
}

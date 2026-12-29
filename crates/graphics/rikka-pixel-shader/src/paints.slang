[shader("compute")]
[numthreads(16, 16, 1)]
void run(uint3 id : SV_DispatchThreadID) {
    int2 pixel = pc.head.pixel(id);
    if (!pc.head.dst.contains(pixel)) {
        return;
    }
    read_knobs();
    float4 color = paint(pixel_at((float2(pixel) + 0.5) / pc.scale));
    bool4 broken = isnan(color) || isinf(color);
    color = any(broken) ? float4(0.0) : color;
    color.a = clamp(color.a, 0.0, 1.0);
    pc.head.dst.store(pixel, pc.head.clamped(color));
}

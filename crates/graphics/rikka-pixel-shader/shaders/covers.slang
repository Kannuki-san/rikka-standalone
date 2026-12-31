[shader("compute")]
[numthreads(64, 1, 1)]
void run(uint3 id : SV_DispatchThreadID) {
    uint index = id.x + id.y * pc.stride;
    if (index >= pc.count) {
        return;
    }
    read_knobs();
    Texel texel = pc.texels[index];
    Place p;
    p.at = texel.position;
    p.normal = texel.normal;
    p.uv = texel.uv;
    p.openness = texel.openness;
    p.curvature = texel.curvature;
    p.seed = pc.seed;
    float4 color = paint(p);
    bool4 broken = isnan(color) || isinf(color);
    pc.colors[index] = clamp(any(broken) ? float4(0.0) : color, 0.0, 1.0);
}

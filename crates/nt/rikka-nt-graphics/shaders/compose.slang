static const uint NO_IMAGE = 0xffffffff;
static const uint GRADIENT = 0xfffffffe;
static const uint IS_OPAQUE = 1 << 4;
static const uint IS_LINEAR = 1 << 5;
static const uint IS_HDR10 = 1 << 10;
static const uint IS_NEAREST = 1 << 6;
static const uint PAINT_IS_ALONE = 1 << 7;
static const uint MASK_IS_ALONE = 1 << 8;
static const uint IS_LEAST = 1 << 9;
static const uint AROUND = 1 << 0;
static const uint REPEATS = 1 << 1;
static const uint MIRRORS = 1 << 2;

// Edges are in the order left, top, right, bottom. A way is three rows that
// take the row of x, y and one to a row whose last number divides the others,
// or, for paints and masks, a matrix of two by two followed by an offset.
struct Quad {
    float4 area;
    float4 way[3];
    float4 color;
    float4 paint_way;
    float4 paint_bounds;
    float4 mask_way;
    float4 mask_bounds;
    float4 shifts;
    float4 clip;
    // Two points for a gradient along a line, or the center and the radius of
    // one around a point, whose origin follows.
    float4 course;
    float4 origin;
    // The image to paint with, that of the mask, flags whose lowest four bits
    // are the soft edges, and the first clip above how many there are.
    uint4 what;
    // The first color of the gradient, how many there are, and flags.
    uint4 gradient;
};

struct Clip {
    float4 way[3];
    float4 area;
    // Upper left, upper right, lower left, lower right.
    float4 radii_x;
    float4 radii_y;
};

struct Stop {
    float4 color;
    float4 place;
};

struct Push {
    Quad *quads;
    Clip *clips;
    Stop *stops;
    void *filters;
    float2 extent;
};

[[vk::push_constant]] ConstantBuffer<Push> pc;
[[vk::binding(0, 0)]] SamplerState smooth;
[[vk::binding(1, 0)]] Texture2D<float4> images[];
[[vk::binding(2, 0)]] SamplerState nearest;

struct Varyings {
    float4 position : SV_Position;
    float2 at;
    nointerpolation uint index;
};

float3 project(float4 way[3], float2 at) {
    return way[0].xyz * at.x + way[1].xyz * at.y + way[2].xyz;
}

// How the projected point moves with each of both numbers.
float2x2 slopes(float4 way[3], float3 projected) {
    float2 place = projected.xy / projected.z;
    return float2x2(
        (way[0].xy - place * way[0].z) / projected.z,
        (way[1].xy - place * way[1].z) / projected.z);
}

// How many pixels apart the edges of a square with sides of one are.
float2 spread(float2x2 slope) {
    float area = abs(determinant(slope));
    return max(area / max(float2(length(slope[1]), length(slope[0])), 1e-6), 1e-6);
}

[shader("vertex")]
Varyings vertex(uint corner : SV_VulkanVertexID, uint index : SV_VulkanInstanceID) {
    Quad quad = pc.quads[index];
    bool2 is_last = bool2((corner & 1) != 0, (corner & 2) != 0);
    float2 at = select(is_last, quad.area.zw, quad.area.xy);
    float3 projected = project(quad.way, at);
    if (projected.z > 1e-3) {
        float2 margin = 0.5 / spread(slopes(quad.way, projected));
        at += select(is_last, margin, -margin);
        projected = project(quad.way, at);
    }
    Varyings result;
    result.at = at;
    result.position = float4(projected.xy / pc.extent * 2 - projected.z, 0, projected.z);
    result.index = index;
    return result;
}

float covered(float4 distances) {
    float4 covers = saturate(distances + 0.5);
    return min(covers.x, covers.z) * min(covers.y, covers.w);
}

float clip_cover(Clip clip, float2 pixel) {
    float3 projected = project(clip.way, pixel);
    if (projected.z <= 0) {
        return 0;
    }
    float2 at = projected.xy / projected.z;
    float2x2 slope = slopes(clip.way, projected);
    float2 across_x = float2(slope[0].x, slope[1].x);
    float2 across_y = float2(slope[0].y, slope[1].y);
    float2 scale = 1 / max(float2(length(across_x), length(across_y)), 1e-6);
    float4 inside = float4(at - clip.area.xy, clip.area.zw - at);
    float cover = covered(inside * scale.xyxy);
    bool is_right = inside.z < inside.x;
    bool is_low = inside.w < inside.y;
    uint corner = (is_low ? 2 : 0) + (is_right ? 1 : 0);
    float2 radius = float2(clip.radii_x[corner], clip.radii_y[corner]);
    float2 near = float2(is_right ? inside.z : inside.x, is_low ? inside.w : inside.y);
    if (all(radius > 0) && all(near < radius)) {
        float2 off = (radius - near) / radius;
        float len = max(length(off), 1e-6);
        float2 lean = off / (radius * len);
        lean *= float2(is_right ? -1 : 1, is_low ? -1 : 1);
        float2 steepness = lean.x * across_x + lean.y * across_y;
        cover = min(cover, saturate((1 - len) / max(length(steepness), 1e-6) + 0.5));
    }
    return cover;
}

float3 encoded(float3 color) {
    float3 curved = 1.055 * pow(saturate(color), 1 / 2.4) - 0.055;
    return select(color <= 0.0031308, color * 12.92, curved);
}

/// Light behind the curve of SMPTE ST 2084 with the primaries of BT.2020, as
/// a usual screen shows it.
float3 dimmed(float3 color) {
    static const float WHITE = 203;
    static const float3x3 TO_SRGB = float3x3(
        1.660491, -0.587641, -0.072850,
        -0.124550, 1.132900, -0.008349,
        -0.018151, -0.100579, 1.118730);
    float3 raised = pow(saturate(color), 1 / 78.84375);
    float3 light = pow(max(raised - 0.8359375, 0) / (18.8515625 - 18.6875 * raised), 1 / 0.1593017578125);
    return mul(TO_SRGB, light * 10000 / WHITE);
}

float2 follow(float4 way, float2 shift, float2 at) {
    return float2(way.x * at.x + way.z * at.y, way.y * at.x + way.w * at.y) + shift;
}

float4 texel(uint image, float2 place, float4 bounds, uint flags, bool is_alone) {
    float cover = 1;
    if (is_alone) {
        float2 step = max(fwidth(place), 1e-9);
        cover = covered(float4(place - bounds.xy, bounds.zw - place) / step.xyxy);
    }
    float2 inside = clamp(place, bounds.xy, bounds.zw);
    Texture2D<float4> seen = images[NonUniformResourceIndex(image)];
    if ((flags & IS_NEAREST) != 0) {
        return seen.SampleLevel(nearest, inside, 0) * cover;
    }
    return seen.SampleLevel(smooth, inside, 0) * cover;
}

float along(Quad quad, float2 at) {
    float2 first = quad.course.xy;
    float2 second = quad.course.zw;
    if ((quad.gradient.z & AROUND) == 0) {
        float2 way = second - first;
        return dot(at - first, way) / max(dot(way, way), 1e-12);
    }
    float2 radius = max(second, 1e-6);
    float2 from = (at - first - quad.origin.xy) / radius;
    float2 origin = quad.origin.xy / radius;
    float a = dot(from, from);
    if (a < 1e-12) {
        return 0;
    }
    float b = dot(from, origin);
    float c = min(dot(origin, origin) - 1, -1e-6);
    float reach = (-b + sqrt(max(b * b - a * c, 0))) / a;
    return 1 / max(reach, 1e-6);
}

float4 graded(Quad quad, float2 at) {
    float place = along(quad, at);
    uint flags = quad.gradient.z;
    if ((flags & REPEATS) != 0) {
        place = frac(place);
    } else if ((flags & MIRRORS) != 0) {
        float turn = frac(place / 2) * 2;
        place = turn > 1 ? 2 - turn : turn;
    }
    Stop *stops = pc.stops + quad.gradient.x;
    uint count = quad.gradient.y;
    float4 color = stops[0].color;
    for (uint index = 1; index < count; index++) {
        float first = stops[index - 1].place.x;
        float last = stops[index].place.x;
        float share = last > first ? saturate((place - first) / (last - first)) : (place >= last ? 1 : 0);
        color = lerp(color, stops[index].color, share);
    }
    return float4(color.rgb * color.a, color.a);
}

float4 painted(Quad quad, uint flags, float2 at) {
    float2 place = follow(quad.paint_way, quad.shifts.xy, at);
    if (quad.what.x == GRADIENT) {
        return graded(quad, place);
    }
    float4 paint = texel(quad.what.x, place, quad.paint_bounds, flags, (flags & PAINT_IS_ALONE) != 0);
    if ((flags & IS_OPAQUE) != 0) {
        paint.a = 1;
    }
    if ((flags & IS_LINEAR) != 0) {
        float alpha = max(paint.a, 1e-6);
        paint.rgb = encoded(paint.rgb / alpha) * paint.a;
    }
    if ((flags & IS_HDR10) != 0) {
        float alpha = max(paint.a, 1e-6);
        paint.rgb = encoded(dimmed(paint.rgb / alpha)) * paint.a;
    }
    return paint;
}

[shader("fragment")]
float4 fragment(Varyings input) : SV_Target {
    Quad quad = pc.quads[input.index];
    uint flags = quad.what.z;
    float2 pixel = input.position.xy;
    float2 scale = spread(slopes(quad.way, project(quad.way, input.at)));
    float4 inside = float4(input.at - quad.area.xy, quad.area.zw - input.at) * scale.xyxy;
    float4 covers;
    for (uint edge = 0; edge < 4; edge++) {
        bool is_soft = (flags & (1 << edge)) != 0;
        covers[edge] = is_soft ? saturate(inside[edge] + 0.5) : (inside[edge] >= 0 ? 1 : 0);
    }
    float cover = min(covers.x, covers.z) * min(covers.y, covers.w);
    cover *= covered(float4(pixel - quad.clip.xy, quad.clip.zw - pixel));
    uint first = quad.what.w >> 8;
    uint count = quad.what.w & 0xff;
    for (uint index = 0; index < count; index++) {
        cover *= clip_cover(pc.clips[first + index], pixel);
    }
    float4 color = quad.color;
    if (quad.what.x != NO_IMAGE) {
        color *= painted(quad, flags, input.at);
    }
    if (quad.what.y != NO_IMAGE) {
        float2 place = follow(quad.mask_way, quad.shifts.zw, input.at);
        color *= texel(quad.what.y, place, quad.mask_bounds, flags, (flags & MASK_IS_ALONE) != 0).a;
    }
    color *= cover;
    if ((flags & IS_LEAST) != 0) {
        color.rgb += 1 - color.a;
    }
    return color;
}

// How the numbers of a picture lie in its images.
static const uint IS_RGBA = 1;
static const uint HAS_TWO_PLANES = 2;
static const uint HAS_THREE_PLANES = 3;
static const uint IS_YUYV = 4;
static const uint IS_UYVY = 5;
static const uint IS_VUYA = 6;
static const uint IS_UYVA = 7;

// What is drawn: everything, or a part that lies by itself.
static const uint WHOLE = 0;
static const uint LUMA = 1;
static const uint CHROMA = 2;
static const uint YUYV = 3;
static const uint UYVY = 4;
static const uint VUYA = 5;
static const uint UYVA = 6;
static const uint BLUE = 7;
static const uint RED = 8;

static const uint LINEAR = 0;
static const uint GAMMA_22 = 1;
static const uint GAMMA_24 = 2;
static const uint PQ = 3;

struct Push {
    float4 decode[3];
    float4 encode[3];
    // From light to light. Behind the rows: how bright the source gets, how
    // opaque it is, and whether its own opacity counts.
    float4 light[3];
    // From places in the target to places in the source, and how many texels
    // of that one of the target covers.
    float4 across;
    float4 down;
    float4 seen;
    // The brightness that is left out, how far chroma of the target lies above
    // the middle of two rows, and how far that of the source does.
    float4 key;
    // How the source lies, what is drawn, the curves with whether light
    // changes, and the field with whether there is one.
    uint4 what;
};

[[vk::push_constant]] ConstantBuffer<Push> pc;
[[vk::binding(0, 0)]] SamplerState linear_sampler;
[[vk::binding(1, 0)]] Texture2D<float4> images[3];

[shader("vertex")]
float4 vertex(uint corner : SV_VulkanVertexID) : SV_Position {
    float2 at = float2((corner & 1) != 0 ? 3 : -1, (corner & 2) != 0 ? 3 : -1);
    return float4(at, 0, 1);
}

float2 size_of(uint image) {
    uint2 size;
    images[image].GetDimensions(size.x, size.y);
    return float2(size);
}

// Samples between texels, or between rows of one field.
float4 sampled(uint image, float2 at) {
    float2 size = size_of(image);
    if (pc.what.w == 0) {
        return images[image].SampleLevel(linear_sampler, at / size, 0);
    }
    float field = float(pc.what.w - 1);
    float row = (at.y - 0.5 - field) / 2;
    float first = clamp(floor(row), 0, size.y / 2 - 1);
    float second = min(first + 1, size.y / 2 - 1);
    float2 rows = float2(first, second) * 2 + field + 0.5;
    float4 upper = images[image].SampleLevel(linear_sampler, float2(at.x, rows.x) / size, 0);
    float4 lower = images[image].SampleLevel(linear_sampler, float2(at.x, rows.y) / size, 0);
    return lerp(upper, lower, saturate(row - first));
}

// Brightness of texels that hold two each.
float paired_luma(float2 at, bool is_second_first) {
    float2 size = size_of(0);
    float2 corner = at - 0.5;
    float2 base = floor(corner);
    float2 part = corner - base;
    float values[4];
    for (uint index = 0; index < 4; index++) {
        float2 place = clamp(base + float2(index & 1, index >> 1), 0, float2(size.x * 2, size.y) - 1);
        uint2 texel = uint2(place);
        float4 pair = images[0].Load(int3(texel.x / 2, texel.y, 0));
        float2 lumas = is_second_first ? pair.yw : pair.xz;
        values[index] = (texel.x & 1) != 0 ? lumas.y : lumas.x;
    }
    return lerp(lerp(values[0], values[1], part.x), lerp(values[2], values[3], part.x), part.y);
}

// Where the chroma of a place lies in an image of half the width, and maybe
// half the height.
float2 chroma_place(float2 at, bool is_half_as_high) {
    float2 offset = float2(0.25, is_half_as_high ? pc.key.w : 0);
    float2 scale = float2(0.5, is_half_as_high ? 0.5 : 1);
    float4 edges = pc.seen * scale.xyxy;
    float2 least = min(edges.xy + 0.5, edges.zw - 0.5);
    float2 most = max(edges.xy + 0.5, edges.zw - 0.5);
    return clamp(at * scale + offset, least, most);
}

float4 texel(float2 at) {
    float2 middle = (pc.seen.xy + pc.seen.zw) / 2;
    at = clamp(at, min(pc.seen.xy + 0.5, middle), max(pc.seen.zw - 0.5, middle));
    switch (pc.what.x) {
        case IS_RGBA:
            return sampled(0, at);
        case HAS_TWO_PLANES:
            return float4(sampled(0, at).x, sampled(1, chroma_place(at, true)).xy, 1);
        case HAS_THREE_PLANES: {
            float2 place = chroma_place(at, true);
            return float4(sampled(0, at).x, sampled(1, place).x, sampled(2, place).x, 1);
        }
        case IS_YUYV:
            return float4(paired_luma(at, false), sampled(0, chroma_place(at, false)).yw, 1);
        case IS_UYVY:
            return float4(paired_luma(at, true), sampled(0, chroma_place(at, false)).xz, 1);
        case IS_VUYA:
            return sampled(0, at).zyxw;
        case IS_UYVA:
            return sampled(0, at).yxzw;
        default:
            return float4(0, 0, 0, 1);
    }
}

// The mean of everything a texel of the target covers.
float4 gathered(float2 at) {
    static const uint MOST = 16;
    float2 covered = max(float2(pc.across.w, pc.down.w), 1);
    uint2 counts = uint2(clamp(ceil(covered - 0.01), 1, MOST));
    float4 sum = 0;
    for (uint y = 0; y < counts.y; y++) {
        for (uint x = 0; x < counts.x; x++) {
            float2 step = (float2(x, y) + 0.5) / float2(counts) - 0.5;
            sum += texel(at + step * covered);
        }
    }
    return sum / float(counts.x * counts.y);
}

float3 to_light(float3 color, uint curve) {
    color = max(color, 0);
    switch (curve) {
        case GAMMA_22:
            return select(color <= 0.04045, color / 12.92, pow((color + 0.055) / 1.055, 2.4));
        case GAMMA_24:
            return pow(color, 2.4);
        case PQ: {
            float3 raised = pow(min(color, 1), 1 / 78.84375);
            float3 part = max(raised - 0.8359375, 0) / (18.8515625 - 18.6875 * raised);
            return pow(part, 1 / 0.1593017578125);
        }
        case LINEAR:
            return color;
        default: {
            float3 scene = select(color <= 0.5, color * color / 3, (exp((color - 0.55991073) / 0.17883277) + 0.28466892) / 12);
            float bright = dot(scene, float3(0.2627, 0.678, 0.0593));
            return scene * pow(max(bright, 1e-6), 0.2);
        }
    }
}

float3 from_light(float3 light, uint curve) {
    light = max(light, 0);
    switch (curve) {
        case GAMMA_22:
            light = min(light, 1);
            return select(light <= 0.0031308, light * 12.92, 1.055 * pow(light, 1 / 2.4) - 0.055);
        case GAMMA_24:
            return pow(min(light, 1), 1 / 2.4);
        case PQ: {
            float3 raised = pow(min(light, 1), 0.1593017578125);
            return pow((0.8359375 + 18.8515625 * raised) / (1 + 18.6875 * raised), 78.84375);
        }
        case LINEAR:
            return light;
        default: {
            float bright = dot(light, float3(0.2627, 0.678, 0.0593));
            float3 scene = light * pow(max(bright, 1e-6), -0.2 / 1.2);
            scene = min(scene, 1);
            return select(scene <= 1.0 / 12, sqrt(3 * scene), 0.17883277 * log(max(12 * scene - 0.28466892, 1e-6)) + 0.55991073);
        }
    }
}

// Leaves what has room as it is and squeezes the rest in below one.
float3 squeezed(float3 light, float peak) {
    static const float KNEE = 0.7;
    float most = max(light.r, max(light.g, light.b));
    if (peak <= 1 || most <= KNEE) {
        return light;
    }
    float over = (min(most, peak) - KNEE) / (1 - KNEE);
    float all = (peak - KNEE) / (1 - KNEE);
    float left = KNEE + (1 - KNEE) * over * (1 + over / (all * all)) / (1 + over);
    return light * (left / most);
}

float3 applied(float4 rows[3], float3 color) {
    float4 whole = float4(color, 1);
    return float3(dot(rows[0], whole), dot(rows[1], whole), dot(rows[2], whole));
}

float4 converted(float2 target) {
    float2 at = float2(
        dot(pc.across.xyz, float3(target, 1)),
        dot(pc.down.xyz, float3(target, 1)));
    float4 color = gathered(at);
    float3 seen = applied(pc.decode, color.rgb);
    float opacity = pc.light[2].w != 0 ? color.a : 1;
    float bright = pc.what.x == IS_RGBA ? dot(seen, float3(0.2126, 0.7152, 0.0722)) : (color.x * 255 - 16) / 219;
    if (bright >= pc.key.x && bright <= pc.key.y) {
        opacity = 0;
    }
    uint from = pc.what.z & 0xff;
    uint to = pc.what.z >> 8 & 0xff;
    if (pc.what.z >> 16 != 0) {
        float3 light = to_light(seen, from);
        light = float3(
            dot(pc.light[0].xyz, light),
            dot(pc.light[1].xyz, light),
            dot(pc.light[2].xyz, light));
        seen = from_light(squeezed(light, pc.light[0].w), to);
    }
    return float4(applied(pc.encode, seen), opacity * pc.light[1].w);
}

[shader("fragment")]
float4 fragment(float4 position : SV_Position) : SV_Target {
    float2 pixel = position.xy;
    uint part = pc.what.y;
    switch (part) {
        case LUMA: {
            float4 color = converted(pixel);
            return float4(color.xxx, color.a);
        }
        case CHROMA:
        case BLUE:
        case RED: {
            float4 color = converted(float2(pixel.x * 2 - 0.5, pixel.y * 2 - pc.key.z));
            float2 chroma = part == CHROMA ? color.yz : (part == BLUE ? color.yy : color.zz);
            return float4(chroma, 0, color.a);
        }
        case YUYV:
        case UYVY: {
            float left = pixel.x * 2 - 0.5;
            float4 first = converted(float2(left, pixel.y));
            float4 second = converted(float2(left + 1, pixel.y));
            return part == YUYV ? float4(first.x, first.y, second.x, first.z)
                                : float4(first.y, first.x, first.z, second.x);
        }
        case VUYA:
            return converted(pixel).zyxw;
        case UYVA:
            return converted(pixel).yxzw;
        default:
            return converted(pixel);
    }
}

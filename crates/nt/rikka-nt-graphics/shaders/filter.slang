static const uint RESIZE = 0;
static const uint BLUR = 1;
static const uint MATRIX = 2;
static const uint BLEND = 3;
static const uint COMPOSITE = 4;
static const uint ARITHMETIC = 5;
static const uint CROSS_FADE = 6;
static const uint MASK = 7;
static const uint LINEAR = 8;
static const uint GAMMA = 9;
static const uint CONTRAST = 10;
static const uint BORDER = 11;
static const uint MOVE = 12;
static const uint NOISE = 13;
static const uint LIGHT = 14;

static const uint POINT = 1;
static const uint SPOT = 2;

static const uint IS_MULTIPLIED = 1 << 0;
static const uint IS_CLAMPED = 1 << 1;
static const uint IS_NEAREST = 1 << 2;
static const uint IS_DOWN = 1 << 3;
static const uint FIRST_IS_OFF = 1 << 4;
static const uint IS_SHINE = 1 << 8;

struct Filter {
    // What it does, a mode of that, flags, and how many inputs there are.
    uint4 what;
    uint4 images;
    // How much of each image is used, across and down.
    float4 shares;
    // How large a texel of each image is.
    float4 texels;
    float4 bounds;
    float4 numbers[5];
};

struct Push {
    void *quads;
    void *clips;
    void *stops;
    Filter *filters;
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

[shader("vertex")]
Varyings vertex(uint corner : SV_VulkanVertexID, uint index : SV_VulkanInstanceID) {
    Varyings result;
    result.at = float2(corner & 1, corner >> 1);
    result.position = float4(result.at * 2 - 1, 0, 1);
    result.index = index;
    return result;
}

// A picture at a place, whose edges are at 0 and 1.
float4 seen(Filter filter, uint number, float2 at) {
    float2 share = number == 0 ? filter.shares.xy : filter.shares.zw;
    float2 texel = number == 0 ? filter.texels.xy : filter.texels.zw;
    float2 place = clamp(at * share, texel / 2, max(share - texel / 2, texel / 2));
    bool is_nearest = (filter.what.z & IS_NEAREST) != 0;
    Texture2D<float4> image = images[NonUniformResourceIndex(filter.images[number])];
    if (is_nearest) {
        return image.SampleLevel(nearest, place, 0);
    }
    return image.SampleLevel(smooth, place, 0);
}

float3 straight(float4 color) {
    return color.a > 0 ? color.rgb / color.a : 0;
}

float4 blurred(Filter filter, float2 at) {
    float deviation = filter.numbers[0].x;
    bool is_down = (filter.what.z & IS_DOWN) != 0;
    float2 step = filter.texels.xy / filter.shares.xy * (is_down ? float2(0, 1) : float2(1, 0));
    int reach = int(ceil(deviation * 3));
    float falloff = -0.5 / (deviation * deviation);
    float4 sum = 0;
    float weights = 0;
    for (int first = -reach; first <= reach; first += 2) {
        float one = exp(falloff * first * first);
        float other = first < reach ? exp(falloff * (first + 1) * (first + 1)) : 0;
        float weight = one + other;
        float2 place = at + step * (first + other / weight);
        place = clamp(place, filter.bounds.xy, filter.bounds.zw);
        sum += seen(filter, 0, place) * weight;
        weights += weight;
    }
    return sum / weights;
}

float4 by_matrix(Filter filter, float2 at) {
    float4 color = filter.what.w > 0 ? seen(filter, 0, at) : 0;
    uint flags = filter.what.z;
    bool is_multiplied = (flags & IS_MULTIPLIED) != 0;
    float4 from = is_multiplied ? color : float4(straight(color), color.a);
    float one = is_multiplied && filter.what.w > 0 ? color.a : 1;
    float4 result = from.r * filter.numbers[0] + from.g * filter.numbers[1]
        + from.b * filter.numbers[2] + from.a * filter.numbers[3];
    result += float4(filter.numbers[4].rgb * one, filter.numbers[4].a);
    if ((flags & IS_CLAMPED) != 0) {
        result = saturate(result);
    }
    return is_multiplied ? result : float4(result.rgb * result.a, result.a);
}

float bright(float3 color) {
    return dot(color, float3(0.30, 0.59, 0.11));
}

float3 within(float3 color) {
    float light = bright(color);
    float least = min(color.r, min(color.g, color.b));
    float most = max(color.r, max(color.g, color.b));
    if (least < 0) {
        color = light + (color - light) * light / (light - least);
    }
    if (most > 1) {
        color = light + (color - light) * (1 - light) / (most - light);
    }
    return color;
}

float3 with_brightness(float3 color, float light) {
    return within(color + light - bright(color));
}

float vividness(float3 color) {
    return max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
}

float3 with_vividness(float3 color, float vivid) {
    float least = min(color.r, min(color.g, color.b));
    float range = vividness(color);
    return range > 0 ? (color - least) * vivid / range : 0;
}

float burnt(float below, float above) {
    return below >= 1 ? 1 : (above <= 0 ? 0 : 1 - min(1, (1 - below) / above));
}

float dodged(float below, float above) {
    return below <= 0 ? 0 : (above >= 1 ? 1 : min(1, below / (1 - above)));
}

float softened(float below, float above) {
    if (above <= 0.5) {
        return below - (1 - 2 * above) * below * (1 - below);
    }
    float raised = below <= 0.25 ? ((16 * below - 12) * below + 4) * below : sqrt(below);
    return below + (2 * above - 1) * (raised - below);
}

float met(uint mode, float below, float above) {
    switch (mode) {
    case 0: return below * above;
    case 1: return below + above - below * above;
    case 2: return min(below, above);
    case 3: return max(below, above);
    case 5: return burnt(below, above);
    case 6: return max(below + above - 1, 0);
    case 9: return dodged(below, above);
    case 10: return min(below + above, 1);
    case 11: return below < 0.5 ? 2 * below * above : 1 - 2 * (1 - below) * (1 - above);
    case 12: return softened(below, above);
    case 13: return above < 0.5 ? 2 * below * above : 1 - 2 * (1 - below) * (1 - above);
    case 14: return above < 0.5 ? burnt(below, 2 * above) : dodged(below, 2 * above - 1);
    case 15: return saturate(below + 2 * above - 1);
    case 16: return above < 0.5 ? min(below, 2 * above) : max(below, 2 * above - 1);
    case 17: return below + above >= 1 ? 1 : 0;
    case 18: return abs(below - above);
    case 19: return below + above - 2 * below * above;
    case 24: return max(below - above, 0);
    case 25: return above > 0 ? min(below / above, 1) : 1;
    default: return above;
    }
}

float4 blended(uint mode, float4 below, float4 above) {
    float3 under = straight(below);
    float3 over = straight(above);
    float3 color;
    switch (mode) {
    case 7: color = bright(over) < bright(under) ? over : under; break;
    case 8: color = bright(over) > bright(under) ? over : under; break;
    case 20: color = with_brightness(with_vividness(over, vividness(under)), bright(under)); break;
    case 21: color = with_brightness(with_vividness(under, vividness(over)), bright(under)); break;
    case 22: color = with_brightness(over, bright(under)); break;
    case 23: color = with_brightness(under, bright(over)); break;
    default:
        color = float3(met(mode, under.r, over.r), met(mode, under.g, over.g), met(mode, under.b, over.b));
        break;
    }
    float3 result = color * below.a * above.a + above.rgb * (1 - below.a) + below.rgb * (1 - above.a);
    return float4(saturate(result), below.a + above.a - below.a * above.a);
}

float4 composed(uint mode, float4 below, float4 above) {
    switch (mode) {
    case 0: return above + below * (1 - above.a);
    case 1: return below + above * (1 - below.a);
    case 2: return above * below.a;
    case 3: return below * above.a;
    case 4: return above * (1 - below.a);
    case 5: return below * (1 - above.a);
    case 6: return above * below.a + below * (1 - above.a);
    case 7: return below * above.a + above * (1 - below.a);
    case 8:
    case 12: return above * (1 - below.a) + below * (1 - above.a);
    case 9: return saturate(above + below);
    default: return above;
    }
}

float4 by_curves(Filter filter, float4 color) {
    float4 from = float4(straight(color), color.a);
    float4 result = from;
    for (uint channel = 0; channel < 4; channel++) {
        if ((filter.what.z & (FIRST_IS_OFF << channel)) != 0) {
            continue;
        }
        float4 numbers = filter.numbers[channel];
        result[channel] = filter.what.x == LINEAR
            ? from[channel] * numbers.y + numbers.x
            : numbers.x * pow(max(from[channel], 0), numbers.y) + numbers.z;
    }
    if ((filter.what.z & IS_CLAMPED) != 0) {
        result = saturate(result);
    }
    return float4(result.rgb * result.a, result.a);
}

float4 contrasted(Filter filter, float4 color) {
    float3 from = straight(color);
    if ((filter.what.z & IS_CLAMPED) != 0) {
        from = saturate(from);
    }
    float slope = 1 - 0.75 * filter.numbers[0].x;
    float bend = 2 - 2 * slope;
    float3 low = from * (from * bend + slope);
    float3 high = from * (4 - 3 * slope - from * bend) + slope - 1;
    return float4(select(from < 0.5, low, high) * color.a, color.a);
}

float repeated(uint mode, float place, float first, float last) {
    float len = max(last - first, 1e-6);
    float way = (place - first) / len;
    if (mode == 1) {
        way = frac(way);
    } else if (mode == 2) {
        float turn = frac(way / 2) * 2;
        way = turn > 1 ? 2 - turn : turn;
    }
    return first + saturate(way) * len;
}

float grain(float2 place) {
    float2 cell = frac(place * float2(0.1031, 0.1030));
    float mix = dot(cell, cell.yx + 33.33);
    cell += mix;
    return frac((cell.x + cell.y) * cell.y * 1e3);
}

float4 noise(Filter filter, float2 pixel) {
    float2 place = pixel * filter.numbers[0].xy + filter.numbers[0].zw - 0.5;
    float2 cell = floor(place);
    float2 share = place - cell;
    float upper = lerp(grain(cell), grain(cell + float2(1, 0)), share.x);
    float lower = lerp(grain(cell + float2(0, 1)), grain(cell + 1), share.x);
    return float4(lerp(upper, lower, share.y).xxx, 1);
}

// Light on a flat picture that faces the eye, at a place in its plane.
float4 lit(Filter filter, float2 at) {
    float4 source = filter.numbers[0];
    float4 spot = filter.numbers[1];
    float4 shape = filter.numbers[2];
    float3 color = filter.numbers[3].rgb;
    float2 place = at * filter.numbers[4].xy + filter.numbers[4].zw;
    uint mode = filter.what.y;
    float3 way = mode == POINT || mode == SPOT
        ? normalize(source.xyz - float3(place, 0))
        : source.xyz;
    if (mode == SPOT) {
        float turned = saturate(-dot(way, spot.xyz));
        color *= pow(turned, spot.w) * smoothstep(shape.y, shape.x, turned);
    }
    if ((filter.what.z & IS_SHINE) == 0) {
        return float4(saturate(max(way.z, 0) * source.w * color), 1);
    }
    float middle = normalize(way + float3(0, 0, 1)).z;
    float strength = way.z > 0 ? pow(max(middle, 0), shape.z) * source.w : 0;
    float3 shine = saturate(strength * color);
    float alpha = max(shine.r, max(shine.g, shine.b));
    return float4(shine * alpha, alpha);
}

[shader("fragment")]
float4 fragment(Varyings input) : SV_Target {
    Filter filter = pc.filters[input.index];
    float2 at = input.at;
    uint mode = filter.what.y;
    switch (filter.what.x) {
    case BLUR:
        return blurred(filter, at);
    case MATRIX:
        return by_matrix(filter, at);
    case BLEND:
        return blended(mode, seen(filter, 0, at), seen(filter, 1, at));
    case COMPOSITE:
        return composed(mode, seen(filter, 0, at), seen(filter, 1, at));
    case ARITHMETIC: {
        float4 one = seen(filter, 0, at);
        float4 other = seen(filter, 1, at);
        float4 factors = filter.numbers[0];
        float4 result = factors.x * one * other + factors.y * one + factors.z * other + factors.w;
        return (filter.what.z & IS_CLAMPED) != 0 ? saturate(result) : result;
    }
    case CROSS_FADE:
        return lerp(seen(filter, 0, at), seen(filter, 1, at), filter.numbers[0].x);
    case MASK:
        return seen(filter, 0, at) * seen(filter, 1, at).a;
    case LINEAR:
    case GAMMA:
        return by_curves(filter, seen(filter, 0, at));
    case CONTRAST:
        return contrasted(filter, seen(filter, 0, at));
    case BORDER: {
        float2 place = float2(
            repeated(mode & 0xf, at.x, filter.bounds.x, filter.bounds.z),
            repeated(mode >> 4, at.y, filter.bounds.y, filter.bounds.w));
        return seen(filter, 0, place);
    }
    case MOVE: {
        float4 way = filter.numbers[0];
        float2 place = at.x * way.xy + at.y * way.zw + filter.numbers[1].xy;
        bool is_inside = all(place >= 0) && all(place <= 1);
        return is_inside ? seen(filter, 0, place) : 0;
    }
    case NOISE:
        return noise(filter, input.position.xy);
    case LIGHT:
        return lit(filter, at);
    default:
        return seen(filter, 0, at);
    }
}

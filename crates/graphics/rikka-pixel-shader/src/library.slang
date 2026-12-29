// One pixel. `at` and `size` are in picture pixels, y down; `uv` runs 0 to 1; `layer` is what the
// layer holds here, straight alpha.
struct Pixel {
    float2 at;
    float2 uv;
    float2 size;
    float4 layer;
    float time;
    uint seed;
}

// One point of a material. Begin with `Surface s = {};` and set what differs. `height` is in pixels, `depth` is how many of them the height map spans.
struct Surface {
    float3 color = float3(0.5);
    float alpha = 1.0;
    float height = 0.0;
    float depth = 16.0;
    float roughness = 0.6;
    float metallic = 0.0;
    float occlusion = 1.0;
    float3 emission = float3(0.0);
}

// Also there: `float4 layer(float2 at)` reads the layer elsewhere, `float edge(float2 at)` is how
// many pixels a place lies inside the layer's shape, `float3 relief(float2 at, float depth)` is
// the normal of that shape puffed up `depth` pixels, and `float lit(float2 at, float depth,
// float3 light)` how much it faces a light (x right, y down, z to the viewer), -1 to 1.

static const float TAU = 6.28318530718;

// 0 to 1 between two edges, linear.
float ramp(float from, float to, float x) {
    return clamp((x - from) / (to - from), 0.0, 1.0);
}

// 1 inside, 0 outside, one pixel soft; `d` is a signed distance in pixels, negative inside.
float inside(float d) {
    return clamp(0.5 - d, 0.0, 1.0);
}

// `over` laid on `under`, both straight alpha.
float4 over(float4 top, float4 under) {
    float alpha = top.a + under.a * (1.0 - top.a);
    float3 color = top.rgb * top.a + under.rgb * under.a * (1.0 - top.a);
    return float4(color / max(alpha, 1e-6), alpha);
}

// A color from 0xRRGGBB.
float3 rgb(uint hex) {
    return float3(float((hex >> 16u) & 255u), float((hex >> 8u) & 255u), float(hex & 255u)) / 255.0;
}

// Hue in turns, saturation and value 0 to 1.
float3 hsv(float h, float s, float v) {
    float3 c = clamp(abs(frac(h + float3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
    return v * lerp(float3(1.0), c, s);
}

// A soft mix in light rather than in stored values, which keeps the middle of two colors clean.
float3 blend(float3 a, float3 b, float t) {
    float3 mixed = lerp(pow(max(a, 0.0), float3(2.2)), pow(max(b, 0.0), float3(2.2)), t);
    return pow(mixed, float3(1.0 / 2.2));
}

// `v` turned clockwise by `angle` radians.
float2 turned(float2 v, float angle) {
    float c = cos(angle);
    float s = sin(angle);
    return float2(v.x * c - v.y * s, v.x * s + v.y * c);
}

uint scrambled(uint3 v) {
    v = v * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> 16u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v.x;
}

// A random number 0 to 1 for a cell.
float random(int2 cell, uint seed) {
    return float(scrambled(uint3(uint2(cell), seed)) >> 8u) / 16777216.0;
}

int2 wrapped(int2 cell, int2 period) {
    int2 p = max(period, int2(1));
    int2 inside = ((cell % p) + p) % p;
    return int2(period.x > 0 ? inside.x : cell.x, period.y > 0 ? inside.y : cell.y);
}

// Smooth noise 0 to 1. It repeats after `period` cells, so with x = uv * period
// it tiles; `int2(0)` never repeats.
float noise(float2 x, int2 period, uint seed) {
    int2 cell = int2(floor(x));
    float2 f = frac(x);
    float2 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    float corner[4];
    for (int i = 0; i < 4; i++) {
        int2 step = int2(i & 1, i >> 1);
        float angle = random(wrapped(cell + step, period), seed) * TAU;
        corner[i] = dot(float2(cos(angle), sin(angle)), f - float2(step));
    }
    float value = lerp(lerp(corner[0], corner[1], u.x), lerp(corner[2], corner[3], u.x), u.y);
    return clamp(value * 0.7071 + 0.5, 0.0, 1.0);
}

// Noise at `octaves` sizes, each half the one before, 0 to 1. Tiles like `noise`.
float fbm(float2 x, int2 period, int octaves, uint seed) {
    float sum = 0.0;
    float weight = 0.0;
    float share = 1.0;
    for (int i = 0; i < 10; i++) {
        if (i >= octaves) {
            break;
        }
        sum += share * noise(x, period, seed + uint(i) * 101u);
        weight += share;
        share *= 0.5;
        x *= 2.0;
        period *= 2;
    }
    return sum / max(weight, 1e-6);
}

// Cells around scattered points: x the distance to the nearest point, y the distance to the
// border between cells, z a random number of the cell. In cell units. Tiles like `noise`.
float3 cells(float2 x, int2 period, uint seed) {
    int2 cell = int2(floor(x));
    float first = 9.0;
    float second = 9.0;
    float id = 0.0;
    for (int i = 0; i < 25; i++) {
        int2 here = cell + int2(i % 5 - 2, i / 5 - 2);
        int2 key = wrapped(here, period);
        float2 point = float2(here) + float2(random(key, seed), random(key, seed + 7u));
        float d = distance(x, point);
        if (d < first) {
            second = first;
            first = d;
            id = random(key, seed + 13u);
        } else if (d < second) {
            second = d;
        }
    }
    return float3(first, (second - first) * 0.5, id);
}

// Signed distances in pixels, negative inside.
float circle(float2 at, float2 center, float radius) {
    return distance(at, center) - radius;
}

float box(float2 at, float2 center, float2 half_size, float round) {
    float2 q = abs(at - center) - half_size + round;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - round;
}

// A line whose width goes from `r0` at `a` to `r1` at `b`, such as an ink stroke or a hair strand.
float stroke(float2 at, float2 a, float2 b, float r0, float r1) {
    float2 along = b - a;
    float t = clamp(dot(at - a, along) / max(dot(along, along), 1e-6), 0.0, 1.0);
    return distance(at, a + along * t) - lerp(r0, r1, t);
}

// Two shapes melted into each other over `k` pixels.
float melt(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / max(k, 1e-6);
    return min(a, b) - h * h * k * 0.25;
}

// Cel shading: 0 in shade, 1 in light, with the border at `at` and `soft` wide.
float cel(float light, float at, float soft) {
    return smoothstep(at - soft * 0.5, at + soft * 0.5, light);
}

// Light along the outline that faces away from the viewer.
float rim(float3 normal, float width) {
    return smoothstep(1.0 - width, 1.0, 1.0 - normal.z);
}

// The band of shine on hair: `t` runs from root to tip, `across` over the strands.
float hair_shine(float t, float across, float at, float width, uint seed) {
    float jag = noise(float2(across, 0.5), int2(4096), seed) - 0.5;
    float thin = lerp(0.45, 1.0, noise(float2(across * 0.35, 9.5), int2(4096), seed + 3u));
    return smoothstep(width * thin, width * thin * 0.5, abs(t - at + jag * width));
}

// Dots of a print screen, larger where `tone` (0 white, 1 black) is darker.
float halftone(float2 at, float spacing, float angle, float tone) {
    float2 cell = frac(turned(at, angle) / spacing) - 0.5;
    return inside((length(cell) - sqrt(clamp(tone, 0.0, 1.0)) * 0.7) * spacing);
}

// Pen lines, thicker and crossed where `tone` is darker.
float hatch(float2 at, float spacing, float angle, float tone) {
    float a = abs(frac(turned(at, angle).x / spacing) - 0.5);
    float b = abs(frac(turned(at, angle + 1.2).x / spacing) - 0.5);
    float first = inside((a - clamp(tone, 0.0, 1.0) * 0.4) * spacing);
    float second = inside((b - clamp(tone * 2.0 - 1.0, 0.0, 1.0) * 0.4) * spacing);
    return max(first, second);
}

// The stroke of a loaded brush over `at`: x and y are where it was set down, to read its color
// from, z is the height of the paint for light, 0 to 1. `size` is the length and width of strokes
// that run along `angle`. Lay large ones first and small ones where there is detail.
float3 brushed(float2 at, float angle, float2 size, uint seed) {
    float2 x = turned(at, -angle) / size;
    int2 cell = int2(floor(x));
    float3 best = float3(x, 0.5);
    float highest = -1.0;
    for (int i = 0; i < 25; i++) {
        int2 here = cell + int2(i % 5 - 2, i / 5 - 2);
        float2 middle = float2(here) + float2(random(here, seed), random(here, seed + 7u));
        float2 off = x - middle;
        off.y += (off.x * off.x - 0.2) * (random(here, seed + 13u) - 0.5) * 0.7;
        float ragged = (noise(float2(off.y * 9.0, float(here.x * 31 + here.y)), int2(0), seed) - 0.5) * 0.7;
        bool covers = abs(off.x + ragged) < 0.95 && abs(off.y) < 0.8;
        float order = random(here, seed + 19u);
        if (covers && order > highest) {
            highest = order;
            float bristle = noise(float2(off.x * 1.5, off.y * 14.0 + order * 40.0), int2(0), seed + 23u);
            float ridge = smoothstep(0.45, 0.8, abs(off.y));
            best = float3(middle, clamp(bristle * 0.7 + ridge * 0.4, 0.0, 1.0));
        }
    }
    return float3(turned(best.xy * size, angle), best.z);
}

// The grain of paper, around 0.5.
float paper(float2 at, uint seed) {
    float fibre = fbm(at * float2(0.05, 0.35), int2(4096), 3, seed);
    return lerp(fbm(at * 0.25, int2(4096), 4, seed + 5u), fibre, 0.35);
}

// How strongly a wash of watercolor holds pigment at `inner` pixels from its edge.
float wash(float inner, float2 at, uint seed) {
    float rim = exp(-inner / 3.0) * 0.6;
    float pools = fbm(at * 0.012, int2(4096), 4, seed);
    return clamp(0.45 + rim + (pools - 0.5) * 0.7, 0.0, 1.0);
}

// Smooth noise 0 to 1 in space, or in the plane with time as z. In patches of size 1; never repeats.
float noise(float3 x, uint seed) {
    int3 cell = int3(floor(x));
    float3 f = frac(x);
    float3 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    float value = 0.0;
    for (int i = 0; i < 8; i++) {
        int3 step = int3(i & 1, (i >> 1) & 1, i >> 2);
        uint scattered = scrambled(uint3(uint2(cell.xy + step.xy), seed + uint(cell.z + step.z) * 7919u));
        float around = float(scattered >> 16u) / 65536.0 * TAU;
        float up = float(scattered & 65535u) / 32768.0 - 1.0;
        float3 toward = float3(cos(around) * sqrt(1.0 - up * up), sin(around) * sqrt(1.0 - up * up), up);
        float3 share = lerp(1.0 - u, u, float3(step));
        value += dot(toward, f - float3(step)) * share.x * share.y * share.z;
    }
    return clamp(value * 0.8 + 0.5, 0.0, 1.0);
}

// Noise in space at `octaves` sizes, each half the one before, 0 to 1.
float fbm(float3 x, int octaves, uint seed) {
    float sum = 0.0;
    float weight = 0.0;
    float share = 1.0;
    for (int i = 0; i < 10; i++) {
        if (i >= octaves) {
            break;
        }
        sum += share * noise(x, seed + uint(i) * 101u);
        weight += share;
        share *= 0.5;
        x *= 2.0;
    }
    return sum / max(weight, 1e-6);
}

// Cells around points scattered in space: x the distance to the nearest point, y how far the
// second one is beyond it (0 on a border), z a random number of the cell.
float3 cells(float3 x, uint seed) {
    int3 cell = int3(floor(x));
    float first = 9.0;
    float second = 9.0;
    float id = 0.0;
    for (int i = 0; i < 27; i++) {
        int3 here = cell + int3(i % 3 - 1, (i / 3) % 3 - 1, i / 9 - 1);
        uint3 key = uint3(uint2(here.xy), seed + uint(here.z) * 7919u);
        float3 point = float3(here) + float3(
            float(scrambled(key) >> 8u),
            float(scrambled(key + uint3(0u, 0u, 31u)) >> 8u),
            float(scrambled(key + uint3(0u, 0u, 67u)) >> 8u)) / 16777216.0;
        float d = distance(x, point);
        if (d < first) {
            second = first;
            first = d;
            id = float(scrambled(key + uint3(0u, 0u, 97u)) >> 8u) / 16777216.0;
        } else {
            second = min(second, d);
        }
    }
    return float3(first, second - first, id);
}

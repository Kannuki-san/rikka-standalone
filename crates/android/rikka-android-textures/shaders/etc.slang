import copies;

[[vk::constant_id(0)]] const uint KIND = 0;

static const uint OPAQUE = 0;
static const uint PUNCHED = 1;
static const uint WITH_ALPHA = 2;
static const uint RED = 3;
static const uint RED_GREEN = 4;
static const uint SIGNED_RED = 5;
static const uint SIGNED_RED_GREEN = 6;

static const int2 STEPS[8] = {
    int2(2, 8), int2(5, 17), int2(9, 29), int2(13, 42),
    int2(18, 60), int2(24, 80), int2(33, 106), int2(47, 183),
};
static const int DISTANCES[8] = { 3, 6, 11, 16, 23, 32, 41, 64 };
static const int4 HALF_STEPS[16] = {
    int4(2, 5, 8, 14), int4(2, 6, 9, 12), int4(1, 4, 7, 12), int4(1, 3, 5, 12),
    int4(2, 5, 7, 11), int4(2, 6, 8, 10), int4(3, 6, 7, 10), int4(2, 4, 7, 10),
    int4(1, 5, 7, 9), int4(1, 4, 7, 9), int4(1, 3, 7, 9), int4(1, 4, 6, 9),
    int4(2, 3, 6, 9), int4(0, 1, 2, 9), int4(3, 5, 7, 8), int4(2, 4, 6, 8),
};

uint big_endian(uint word) {
    return word << 24 | (word & 0xff00) << 8 | word >> 8 & 0xff00 | word >> 24;
}

uint2 half_of(uint3 at, uint words, uint first) {
    return uint2(big_endian(word_of(at, words, first)), big_endian(word_of(at, words, first + 1)));
}

int modifier(uint2 half, uint2 texel) {
    uint shift = 45 - 3 * (texel.x * 4 + texel.y);
    uint low = shift < 32 ? half.y >> shift : 0;
    uint high = shift >= 32 ? half.x >> shift - 32 : shift > 29 ? half.x << 32 - shift : 0;
    uint index = (low | high) & 7;
    int step = HALF_STEPS[half.x >> 16 & 15][index & 3];
    return (index & 4) != 0 ? step : -step - 1;
}

float alpha_of(uint2 half, uint2 texel) {
    int value = int(half.x >> 24) + modifier(half, texel) * int(half.x >> 20 & 15);
    return float(clamp(value, 0, 255)) / 255;
}

float channel_of(uint2 half, uint2 texel, bool is_signed) {
    int factor = int(half.x >> 20 & 15);
    int step = modifier(half, texel) * (factor == 0 ? 1 : factor * 8);
    if (is_signed) {
        int base = max(int(half.x) >> 24, -127);
        return float(clamp(base * 8 + step, -1023, 1023)) / 1023;
    }
    int base = int(half.x >> 24);
    return float(clamp(base * 8 + 4 + step, 0, 2047)) / 2047;
}

int3 from_four(uint3 color) {
    return int3(color * 17);
}

int3 from_five(int3 color) {
    return color << 3 | color >> 2;
}

float4 shown(int3 color) {
    return float4(float3(clamp(color, 0, 255)) / 255, 1);
}

float4 color_of(uint2 half, uint2 texel) {
    const float4 NOTHING = float4(0);
    uint high = half.x;
    uint low = half.y;
    uint place = texel.x * 4 + texel.y;
    uint index = (low >> 16 + place & 1) << 1 | low >> place & 1;
    bool is_marked = (high & 2) != 0;
    bool is_opaque = KIND != PUNCHED || is_marked;
    bool is_flipped = (high & 1) != 0;

    int3 base = int3(high >> 27 & 31, high >> 19 & 31, high >> 11 & 31);
    int3 offset = int3(int(high << 5) >> 29, int(high << 13) >> 29, int(high << 21) >> 29);
    int3 other = base + offset;
    bool is_separate = KIND != PUNCHED && !is_marked;
    bool3 is_beyond = other < 0 || other > 31;
    if (!is_separate && is_beyond.x) {
        if (!is_opaque && index == 2)
            return NOTHING;
        int3 one = from_four(uint3((high >> 27 & 3) << 2 | high >> 24 & 3, high >> 20 & 15, high >> 16 & 15));
        int3 two = from_four(uint3(high >> 12 & 15, high >> 8 & 15, high >> 4 & 15));
        int distance = DISTANCES[(high >> 2 & 3) << 1 | high & 1];
        switch (index) {
        case 0: return shown(one);
        case 1: return shown(two + distance);
        case 2: return shown(two);
        default: return shown(two - distance);
        }
    }
    if (!is_separate && is_beyond.y) {
        if (!is_opaque && index == 2)
            return NOTHING;
        uint3 one = uint3(
            high >> 27 & 15,
            (high >> 24 & 7) << 1 | high >> 20 & 1,
            (high >> 19 & 1) << 3 | high >> 15 & 7);
        uint3 two = uint3(high >> 11 & 15, high >> 7 & 15, high >> 3 & 15);
        bool is_ordered = (one.r << 8 | one.g << 4 | one.b) >= (two.r << 8 | two.g << 4 | two.b);
        int distance = DISTANCES[(high >> 2 & 1) << 2 | (high & 1) << 1 | uint(is_ordered)];
        int3 color = from_four((index & 2) == 0 ? one : two);
        return shown(color + ((index & 1) == 0 ? distance : -distance));
    }
    if (!is_separate && is_beyond.z) {
        uint3 origin = uint3(
            high >> 25 & 63,
            (high >> 24 & 1) << 6 | high >> 17 & 63,
            (high >> 16 & 1) << 5 | (high >> 11 & 3) << 3 | high >> 7 & 7);
        uint3 across = uint3((high >> 2 & 31) << 1 | high & 1, low >> 25 & 127, low >> 19 & 63);
        uint3 down = uint3(low >> 13 & 63, low >> 6 & 127, low & 63);
        const uint3 UP = uint3(2, 1, 2);
        const uint3 BACK = uint3(4, 6, 4);
        int3 o = int3(origin << UP | origin >> BACK);
        int3 h = int3(across << UP | across >> BACK);
        int3 v = int3(down << UP | down >> BACK);
        return shown(int(texel.x) * (h - o) + int(texel.y) * (v - o) + 4 * o + 2 >> 2);
    }

    bool is_second = is_flipped ? texel.y >= 2 : texel.x >= 2;
    int3 color;
    if (is_separate) {
        uint shift = is_second ? 0 : 4;
        color = from_four(uint3(high >> 24 + shift & 15, high >> 16 + shift & 15, high >> 8 + shift & 15));
    } else {
        color = from_five(is_second ? other : base);
    }
    int2 step = STEPS[is_second ? high >> 2 & 7 : high >> 5 & 7];
    if (!is_opaque) {
        if (index == 2)
            return NOTHING;
        step.x = 0;
    }
    int change = (index & 1) == 0 ? step.x : step.y;
    return shown(color + ((index & 2) == 0 ? change : -change));
}

[shader("compute")]
[numthreads(8, 8, 1)]
void etc(uint3 at : SV_DispatchThreadID) {
    const uint2 SIZE = uint2(4, 4);
    if (is_outside(at, SIZE))
        return;
    bool is_wide = KIND == WITH_ALPHA || KIND == RED_GREEN || KIND == SIGNED_RED_GREEN;
    uint words = is_wide ? 4 : 2;
    uint2 one = half_of(at, words, 0);
    uint2 two = is_wide ? half_of(at, words, 2) : uint2(0);
    bool is_signed = KIND >= SIGNED_RED;
    for (uint i = 0; i < 16; i++) {
        uint2 texel = uint2(i & 3, i >> 2);
        float4 color;
        if (KIND == WITH_ALPHA)
            color = float4(color_of(two, texel).rgb, alpha_of(one, texel));
        else if (KIND < RED)
            color = color_of(one, texel);
        else
            color = float4(
                channel_of(one, texel, is_signed),
                is_wide ? channel_of(two, texel, is_signed) : 0,
                0, 1);
        store(at, SIZE, texel, color);
    }
}

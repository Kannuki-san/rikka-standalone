import copies;

[[vk::constant_id(0)]] const uint BLOCK_WIDTH = 4;
[[vk::constant_id(1)]] const uint BLOCK_HEIGHT = 4;
[[vk::constant_id(2)]] const bool IS_SRGB = false;

static const uint MOST_WEIGHTS = 64;
static const uint MOST_VALUES = 18;
static const uint PLAIN = 0;
static const uint TRITS = 1;
static const uint QUINTS = 2;
static const float4 BROKEN = float4(1, 0, 1, 1);

static const uint2 WEIGHT_RANGES[12] = {
    uint2(1, PLAIN), uint2(0, TRITS), uint2(2, PLAIN), uint2(0, QUINTS),
    uint2(1, TRITS), uint2(3, PLAIN), uint2(1, QUINTS), uint2(2, TRITS),
    uint2(4, PLAIN), uint2(2, QUINTS), uint2(3, TRITS), uint2(5, PLAIN),
};
static const uint2 COLOR_RANGES[17] = {
    uint2(8, PLAIN), uint2(6, TRITS), uint2(5, QUINTS), uint2(7, PLAIN),
    uint2(5, TRITS), uint2(4, QUINTS), uint2(6, PLAIN), uint2(4, TRITS),
    uint2(3, QUINTS), uint2(5, PLAIN), uint2(3, TRITS), uint2(2, QUINTS),
    uint2(4, PLAIN), uint2(2, TRITS), uint2(1, QUINTS), uint2(3, PLAIN),
    uint2(1, TRITS),
};

struct Grid {
    uint2 size;
    uint2 range;
    uint planes;
    bool is_valid;
}

uint bits_of(uint4 block, uint at, uint count) {
    if (count == 0 || at >= 128)
        return 0;
    uint word = at >> 5;
    uint shift = at & 31;
    uint value = block[word] >> shift;
    if (shift != 0 && word < 3)
        value |= block[word + 1] << (32 - shift);
    return count == 32 ? value : value & ((1u << count) - 1);
}

uint bit(uint value, uint at) {
    return value >> at & 1;
}

uint length_of(uint count, uint2 range) {
    uint length = count * range.x;
    if (range.y == TRITS)
        length += (count * 8 + 4) / 5;
    if (range.y == QUINTS)
        length += (count * 7 + 2) / 3;
    return length;
}

uint trit(uint packed, uint index) {
    uint low;
    uint t3;
    uint t4;
    if ((packed >> 2 & 7) == 7) {
        low = (packed >> 5 & 7) << 2 | packed & 3;
        t3 = 2;
        t4 = 2;
    } else {
        low = packed & 31;
        if ((packed >> 5 & 3) == 3) {
            t4 = 2;
            t3 = bit(packed, 7);
        } else {
            t4 = bit(packed, 7);
            t3 = packed >> 5 & 3;
        }
    }
    uint t0;
    uint t1;
    uint t2;
    if ((low & 3) == 3) {
        t2 = 2;
        t1 = bit(low, 4);
        t0 = bit(low, 3) << 1 | bit(low, 2) & (bit(low, 3) ^ 1);
    } else if ((low >> 2 & 3) == 3) {
        t2 = 2;
        t1 = 2;
        t0 = low & 3;
    } else {
        t2 = bit(low, 4);
        t1 = low >> 2 & 3;
        t0 = bit(low, 1) << 1 | bit(low, 0) & (bit(low, 1) ^ 1);
    }
    switch (index) {
    case 0: return t0;
    case 1: return t1;
    case 2: return t2;
    case 3: return t3;
    default: return t4;
    }
}

uint quint(uint packed, uint index) {
    uint q0;
    uint q1;
    uint q2;
    if ((packed >> 1 & 3) == 3 && (packed >> 5 & 3) == 0) {
        uint is_free = bit(packed, 0) ^ 1;
        q2 = bit(packed, 0) << 2 | (bit(packed, 4) & is_free) << 1 | bit(packed, 3) & is_free;
        q1 = 4;
        q0 = 4;
    } else {
        uint low;
        if ((packed >> 1 & 3) == 3) {
            q2 = 4;
            low = (packed >> 3 & 3) << 3 | (~(packed >> 5) & 3) << 1 | bit(packed, 0);
        } else {
            q2 = packed >> 5 & 3;
            low = packed & 31;
        }
        if ((low & 7) == 5) {
            q1 = 4;
            q0 = low >> 3 & 3;
        } else {
            q1 = low >> 3 & 3;
            q0 = low & 7;
        }
    }
    return index == 0 ? q0 : index == 1 ? q1 : q2;
}

uint limited(uint4 block, uint at, uint count, uint end) {
    return at >= end ? 0 : bits_of(block, at, min(count, end - at));
}

uint2 item(uint4 block, uint start, uint end, uint2 range, uint index) {
    uint bits = range.x;
    if (range.y == TRITS) {
        uint place = index % 5;
        uint at = start + index / 5 * (bits * 5 + 8);
        uint packed = limited(block, at + bits, 2, end)
            | limited(block, at + bits * 2 + 2, 2, end) << 2
            | limited(block, at + bits * 3 + 4, 1, end) << 4
            | limited(block, at + bits * 4 + 5, 2, end) << 5
            | limited(block, at + bits * 5 + 7, 1, end) << 7;
        uint before = (place * 8 + 4) / 5;
        return uint2(limited(block, at + bits * place + before, bits, end), trit(packed, place));
    }
    if (range.y == QUINTS) {
        uint place = index % 3;
        uint at = start + index / 3 * (bits * 3 + 7);
        uint packed = limited(block, at + bits, 3, end)
            | limited(block, at + bits * 2 + 3, 2, end) << 3
            | limited(block, at + bits * 3 + 5, 2, end) << 5;
        uint before = place == 0 ? 0 : place == 1 ? 3 : 5;
        return uint2(limited(block, at + bits * place + before, bits, end), quint(packed, place));
    }
    return uint2(bits_of(block, start + index * bits, bits), 0);
}

uint repeated(uint value, uint bits, uint wanted) {
    uint result = 0;
    for (int left = int(wanted); left > 0;) {
        left -= int(bits);
        result |= left >= 0 ? value << left : value >> -left;
    }
    return result;
}

uint color_value(uint2 item, uint2 range) {
    if (range.y == PLAIN)
        return repeated(item.x, range.x, 8);
    uint lowest = (item.x & 1) != 0 ? 0x1ff : 0;
    uint rest = item.x >> 1;
    uint pattern = 0;
    uint factor = 0;
    if (range.y == TRITS) {
        switch (range.x) {
        case 1: factor = 204; break;
        case 2: factor = 93; pattern = rest * 0x116; break;
        case 3: factor = 44; pattern = rest << 7 | rest << 2 | rest; break;
        case 4: factor = 22; pattern = rest << 6 | rest; break;
        case 5: factor = 11; pattern = rest << 5 | rest >> 2; break;
        default: factor = 5; pattern = rest << 4 | rest >> 4; break;
        }
    } else {
        switch (range.x) {
        case 1: factor = 113; break;
        case 2: factor = 54; pattern = rest * 0x10c; break;
        case 3: factor = 26; pattern = rest << 7 | rest << 1 | rest >> 1; break;
        case 4: factor = 13; pattern = rest << 6 | rest >> 1; break;
        default: factor = 6; pattern = rest << 5 | rest >> 3; break;
        }
    }
    uint value = item.y * factor + pattern ^ lowest;
    return lowest & 0x80 | value >> 2;
}

uint weight_value(uint2 item, uint2 range) {
    uint value;
    if (range.y == PLAIN) {
        value = repeated(item.x, range.x, 6);
    } else if (range.x == 0) {
        static const uint THIRDS[3] = { 0, 32, 63 };
        static const uint FIFTHS[5] = { 0, 16, 32, 47, 63 };
        value = range.y == TRITS ? THIRDS[min(item.y, 2)] : FIFTHS[min(item.y, 4)];
    } else {
        uint lowest = (item.x & 1) != 0 ? 0x7f : 0;
        uint rest = item.x >> 1;
        uint pattern = 0;
        uint factor;
        if (range.y == TRITS) {
            factor = range.x == 1 ? 50 : range.x == 2 ? 23 : 11;
            if (range.x == 2)
                pattern = rest * 0x45;
            if (range.x == 3)
                pattern = rest << 5 | rest;
        } else {
            factor = range.x == 1 ? 28 : 13;
            if (range.x == 2)
                pattern = rest * 0x42;
        }
        value = item.y * factor + pattern ^ lowest;
        value = lowest & 0x20 | value >> 2;
    }
    return value > 32 ? value + 1 : value;
}

Grid grid_of(uint mode) {
    Grid grid;
    grid.is_valid = true;
    uint step;
    uint a = mode >> 5 & 3;
    uint b = mode >> 7 & 3;
    uint is_fine = bit(mode, 9);
    uint is_double = bit(mode, 10);
    if ((mode & 3) != 0) {
        step = bit(mode, 4) | (mode & 3) << 1;
        switch (mode >> 2 & 3) {
        case 0: grid.size = uint2(b + 4, a + 2); break;
        case 1: grid.size = uint2(b + 8, a + 2); break;
        case 2: grid.size = uint2(a + 2, b + 8); break;
        default: grid.size = (b & 2) == 0 ? uint2(a + 2, (b & 1) + 6) : uint2((b & 1) + 2, a + 2); break;
        }
    } else {
        step = bit(mode, 4) | (mode >> 2 & 3) << 1;
        switch (b) {
        case 0: grid.size = uint2(12, a + 2); break;
        case 1: grid.size = uint2(a + 2, 12); break;
        case 2:
            grid.size = uint2(a + 6, (mode >> 9 & 3) + 6);
            is_fine = 0;
            is_double = 0;
            break;
        default:
            grid.size = a == 0 ? uint2(6, 10) : uint2(10, 6);
            grid.is_valid = a < 2;
            break;
        }
    }
    if (step < 2)
        grid.is_valid = false;
    grid.planes = is_double + 1;
    grid.range = WEIGHT_RANGES[max(step, 2) - 2 + is_fine * 6];
    uint count = grid.size.x * grid.size.y * grid.planes;
    uint length = length_of(count, grid.range);
    if (count > MOST_WEIGHTS || length < 24 || length > 96)
        grid.is_valid = false;
    if (grid.size.x > BLOCK_WIDTH || grid.size.y > BLOCK_HEIGHT)
        grid.is_valid = false;
    return grid;
}

uint partition_of(uint seed, uint2 at, uint count) {
    if (count == 1)
        return 0;
    if (BLOCK_WIDTH * BLOCK_HEIGHT < 31)
        at <<= 1;
    seed += (count - 1) * 1024;
    uint random = seed;
    random ^= random >> 15;
    random -= random << 17;
    random += random << 7;
    random += random << 4;
    random ^= random >> 5;
    random += random << 16;
    random ^= random >> 7;
    random ^= random >> 3;
    random ^= random << 6;
    random ^= random >> 17;
    uint first = (seed & 2) != 0 ? 4 : 5;
    uint second = count == 3 ? 6 : 5;
    uint2 shift = (seed & 1) != 0 ? uint2(first, second) : uint2(second, first);
    uint4 across = uint4(random, random >> 8, random >> 16, random >> 24) & 15;
    uint4 down = uint4(random >> 4, random >> 12, random >> 20, random >> 28) & 15;
    across = across * across >> shift.x;
    down = down * down >> shift.y;
    uint4 rest = uint4(random >> 14, random >> 10, random >> 6, random >> 2);
    uint4 weight = across * at.x + down * at.y + rest & 63;
    if (count < 4)
        weight.w = 0;
    if (count < 3)
        weight.z = 0;
    if (all(weight.x >= weight.yzw))
        return 0;
    if (all(weight.y >= weight.zw))
        return 1;
    return weight.z >= weight.w ? 2 : 3;
}

int4 blue_contracted(int4 color) {
    return int4(color.r + color.b >> 1, color.g + color.b >> 1, color.b, color.a);
}

int2 moved(uint offset, uint base) {
    int moved_base = int(base >> 1 | offset & 0x80);
    int moved_offset = int(offset >> 1 & 0x3f);
    if ((moved_offset & 0x20) != 0)
        moved_offset -= 0x40;
    return int2(moved_offset, moved_base);
}

bool ends_of(uint mode, uint v[MOST_VALUES], uint at, out int4 low, out int4 high) {
    uint v0 = v[at];
    uint v1 = v[at + 1];
    uint v2 = mode >= 4 ? v[at + 2] : 0;
    uint v3 = mode >= 4 ? v[at + 3] : 0;
    uint v4 = mode >= 8 ? v[at + 4] : 0;
    uint v5 = mode >= 8 ? v[at + 5] : 0;
    uint v6 = mode >= 12 ? v[at + 6] : 255;
    uint v7 = mode >= 12 ? v[at + 7] : 255;
    low = 0;
    high = 0;
    switch (mode) {
    case 0:
        low = int4(int3(v0), 255);
        high = int4(int3(v1), 255);
        return true;
    case 1: {
        int base = int(v0 >> 2 | v1 & 0xc0);
        low = int4(int3(base), 255);
        high = int4(int3(min(base + int(v1 & 0x3f), 255)), 255);
        return true;
    }
    case 4:
        low = int4(int3(v0), v2);
        high = int4(int3(v1), v3);
        return true;
    case 5: {
        int2 light = moved(v1, v0);
        int2 alpha = moved(v3, v2);
        low = int4(int3(light.y), alpha.y);
        high = int4(int3(light.x + light.y), alpha.x + alpha.y);
        break;
    }
    case 6:
        high = int4(v0, v1, v2, 255);
        low = int4(high.rgb * int(v3) >> 8, 255);
        return true;
    case 10:
        high = int4(v0, v1, v2, v5);
        low = int4(high.rgb * int(v3) >> 8, v4);
        return true;
    case 8:
    case 12:
        low = int4(v0, v2, v4, v6);
        high = int4(v1, v3, v5, v7);
        if (v1 + v3 + v5 < v0 + v2 + v4) {
            int4 contracted = blue_contracted(high);
            high = blue_contracted(low);
            low = contracted;
        }
        return true;
    case 9:
    case 13: {
        int2 red = moved(v1, v0);
        int2 green = moved(v3, v2);
        int2 blue = moved(v5, v4);
        int2 alpha = mode == 13 ? moved(v7, v6) : int2(0, 255);
        low = int4(red.y, green.y, blue.y, alpha.y);
        high = low + int4(red.x, green.x, blue.x, alpha.x);
        if (red.x + green.x + blue.x < 0) {
            int4 contracted = blue_contracted(high);
            high = blue_contracted(low);
            low = contracted;
        }
        break;
    }
    default:
        return false;
    }
    low = clamp(low, 0, 255);
    high = clamp(high, 0, 255);
    return true;
}

void fill(uint3 at, float4 color) {
    for (uint y = 0; y < BLOCK_HEIGHT; y++)
        for (uint x = 0; x < BLOCK_WIDTH; x++)
            store(at, uint2(BLOCK_WIDTH, BLOCK_HEIGHT), uint2(x, y), color);
}

float4 even_color(uint4 block) {
    const uint NOWHERE = 0x1fff;
    bool is_high_range = bit(block.x, 9) != 0;
    bool is_marked = (block.x >> 10 & 3) == 3;
    uint4 place = uint4(
        bits_of(block, 12, 13), bits_of(block, 25, 13),
        bits_of(block, 38, 13), bits_of(block, 51, 13));
    bool is_nowhere = all(place == NOWHERE);
    bool is_ordered = place.x < place.y && place.z < place.w;
    if (is_high_range || !is_marked || !is_nowhere && !is_ordered)
        return BROKEN;
    uint4 color = uint4(block.z & 0xffff, block.z >> 16, block.w & 0xffff, block.w >> 16);
    return float4(color >> 8) / 255;
}

[shader("compute")]
[numthreads(8, 8, 1)]
void astc(uint3 at : SV_DispatchThreadID) {
    const uint2 SIZE = uint2(BLOCK_WIDTH, BLOCK_HEIGHT);
    if (is_outside(at, SIZE))
        return;
    uint4 block = uint4(word_of(at, 4, 0), word_of(at, 4, 1), word_of(at, 4, 2), word_of(at, 4, 3));
    uint mode = block.x & 0x7ff;
    if ((mode & 0x1ff) == 0x1fc)
        return fill(at, even_color(block));

    Grid grid = grid_of(mode);
    uint partitions = (block.x >> 11 & 3) + 1;
    if (!grid.is_valid || partitions == 4 && grid.planes == 2)
        return fill(at, BROKEN);

    uint weight_count = grid.size.x * grid.size.y * grid.planes;
    uint weight_length = length_of(weight_count, grid.range);
    uint below = 128 - weight_length;
    uint color_start = partitions == 1 ? 17 : 29;
    uint modes[4] = { 0, 0, 0, 0 };
    if (partitions == 1) {
        modes[0] = block.x >> 13 & 15;
    } else {
        uint described = bits_of(block, 23, 6);
        if ((described & 3) == 0) {
            for (uint i = 0; i < partitions; i++)
                modes[i] = described >> 2;
        } else {
            uint more = partitions * 3 - 4;
            below -= more;
            described |= bits_of(block, below, more) << 6;
            uint least = (described & 3) - 1;
            for (uint i = 0; i < partitions; i++)
                modes[i] = (least + bit(described, 2 + i)) * 4
                    + (described >> 2 + partitions + i * 2 & 3);
        }
    }
    uint second_channel = 4;
    if (grid.planes == 2) {
        below -= 2;
        second_channel = bits_of(block, below, 2);
    }

    uint value_count = 0;
    for (uint i = 0; i < partitions; i++)
        value_count += (modes[i] >> 2) * 2 + 2;
    if (value_count > MOST_VALUES || below <= color_start)
        return fill(at, BROKEN);
    uint room = below - color_start;
    uint finest = 0;
    while (finest < 17 && length_of(value_count, COLOR_RANGES[min(finest, 16)]) > room)
        finest++;
    if (finest == 17)
        return fill(at, BROKEN);
    uint2 range = COLOR_RANGES[finest];
    uint color_end = color_start + length_of(value_count, range);
    uint values[MOST_VALUES];
    for (uint i = 0; i < MOST_VALUES; i++)
        values[i] = i < value_count ? color_value(item(block, color_start, color_end, range, i), range) : 0;

    bool are_known[4];
    int4 lows[4];
    int4 highs[4];
    uint first = 0;
    for (uint i = 0; i < 4; i++) {
        are_known[i] = false;
        lows[i] = 0;
        highs[i] = 0;
        if (i < partitions) {
            are_known[i] = ends_of(modes[i], values, first, lows[i], highs[i]);
            first += (modes[i] >> 2) * 2 + 2;
        }
    }

    uint4 mirrored = reversebits(block.wzyx);
    uint weights[MOST_WEIGHTS];
    for (uint i = 0; i < weight_count; i++)
        weights[i] = weight_value(item(mirrored, 0, weight_length, grid.range, i), grid.range);

    uint seed = bits_of(block, 13, 10);
    uint2 scale = (1024 + SIZE / 2) / (SIZE - 1);
    for (uint y = 0; y < BLOCK_HEIGHT; y++) {
        for (uint x = 0; x < BLOCK_WIDTH; x++) {
            uint2 place = (scale * uint2(x, y) * (grid.size - 1) + 32) >> 6;
            uint2 corner = place >> 4;
            uint2 part = place & 15;
            uint both = part.x * part.y + 8 >> 4;
            uint4 share = uint4(16 - part.x - part.y + both, part.x - both, part.y - both, both);
            uint start = corner.x + corner.y * grid.size.x;
            uint4 near = uint4(start, start + 1, start + grid.size.x, start + grid.size.x + 1);
            uint2 weight = 0;
            for (uint plane = 0; plane < grid.planes; plane++) {
                uint sum = 8;
                for (uint i = 0; i < 4; i++)
                    if (share[i] != 0)
                        sum += share[i] * weights[min(near[i] * grid.planes + plane, MOST_WEIGHTS - 1)];
                weight[plane] = sum >> 4;
            }
            uint part_number = partition_of(seed, uint2(x, y), partitions);
            int4 low = lows[part_number];
            int4 high = highs[part_number];
            int4 weighed;
            for (uint channel = 0; channel < 4; channel++)
                weighed[channel] = int(channel == second_channel ? weight.y : weight.x);
            low = low << 8 | (IS_SRGB ? int4(0x80) : low);
            high = high << 8 | (IS_SRGB ? int4(0x80) : high);
            int4 color = low * (64 - weighed) + high * weighed + 32 >> 6;
            float4 shown = are_known[part_number] ? float4(color >> 8) / 255 : BROKEN;
            store(at, SIZE, uint2(x, y), shown);
        }
    }
}

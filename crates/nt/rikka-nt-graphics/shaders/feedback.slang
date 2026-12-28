static const uint TEXELS_OF_WORD = 4;
static const uint NOTHING = 0xff;
static const uint FINEST = 0;
static const uint LEVEL = 1;
static const uint FROM_FINEST = 2;
static const uint FROM_LEVEL = 3;

struct Push {
    uint *bits;
    uint *bytes;
    uint width;
    uint height;
    uint bits_row;
    uint bytes_row;
    uint way;
    uint level;
};

[[vk::push_constant]] ConstantBuffer<Push> pc;

uint decoded(uint bits) {
    if (pc.way == FINEST) {
        return bits == 0 ? NOTHING : firstbitlow(bits);
    }
    return (bits >> pc.level & 1) != 0 ? NOTHING : 0;
}

uint encoded(uint bits, uint value) {
    if (pc.way == FROM_FINEST) {
        return value == NOTHING ? 0 : 1u << min(value, 31);
    }
    uint bit = 1u << pc.level;
    return value != 0 ? bits | bit : bits & ~bit;
}

[shader("compute")]
[numthreads(8, 8, 1)]
void main(uint3 thread : SV_DispatchThreadID) {
    uint first = thread.x * TEXELS_OF_WORD;
    if (first >= pc.width || thread.y >= pc.height) {
        return;
    }
    uint *word = pc.bytes + thread.y * pc.bytes_row + thread.x;
    uint *row = pc.bits + thread.y * pc.bits_row;
    bool decodes = pc.way <= LEVEL;
    uint all = decodes ? 0 : *word;
    for (uint texel = 0; texel < TEXELS_OF_WORD && first + texel < pc.width; texel++) {
        uint shift = texel * 8;
        if (decodes) {
            all |= decoded(row[first + texel]) << shift;
        } else {
            row[first + texel] = encoded(row[first + texel], all >> shift & 0xff);
        }
    }
    if (decodes) {
        *word = all;
    }
}

module samples;

public static const uint AVERAGE = 0;
public static const uint LEAST = 1;
public static const uint MOST = 2;

public struct Push {
    // From where in the target to where in the source.
    int2 shift;
    uint count;
    uint way;
};

int3 texel(Push push, float4 position) {
    return int3(int2(position.xy) + push.shift, 0);
}

// Textures do not take vectors of a kind that is only known to be a number.
#define OUTERMOST(Texel)                                                       \
    /** The least or the most of the samples a pixel has. */                   \
    public Texel outermost(                                                    \
        Texture2DMSArray<Texel> from, Push push, float4 position) {            \
        int3 at = texel(push, position);                                       \
        Texel kept = from.Load(at, 0);                                         \
        for (uint index = 1; index < push.count; index++) {                    \
            Texel next = from.Load(at, index);                                 \
            kept = push.way == MOST ? max(kept, next) : min(kept, next);       \
        }                                                                      \
        return kept;                                                           \
    }

OUTERMOST(float4)
OUTERMOST(int4)
OUTERMOST(uint4)

/// What the samples of a pixel are together.
public float4 joined(Texture2DMSArray<float4> from, Push push, float4 position) {
    if (push.way != AVERAGE) {
        return outermost(from, push, position);
    }
    int3 at = texel(push, position);
    float4 sum = 0;
    for (uint index = 0; index < push.count; index++) {
        sum += from.Load(at, index);
    }
    return sum / push.count;
}

static const uint ARGUMENT_WORDS = 26;
static const uint WIDTH_WORD = 22;

struct Push {
    uint *count;
    uint *arguments;
    uint *answers;
    uint stride_words;
    uint most;
};

[[vk::push_constant]] ConstantBuffer<Push> pc;

[shader("compute")]
[numthreads(1, 1, 1)]
void main(uint3 thread : SV_DispatchThreadID) {
    uint *from = pc.arguments + thread.x * pc.stride_words;
    uint *to = pc.answers + thread.x * ARGUMENT_WORDS;
    bool runs = thread.x < min(*pc.count, pc.most);
    for (uint word = 0; word < ARGUMENT_WORDS; word++) {
        to[word] = word == WIDTH_WORD && !runs ? 0 : from[word];
    }
}

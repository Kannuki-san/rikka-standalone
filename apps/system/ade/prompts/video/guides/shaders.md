# Moving pictures from code

`float4 paint(Pixel p)` gives the new color of the pixel, straight alpha, for every frame. `p.time` counts seconds from the start of the clip and runs on over a cut in it; `p.layer` is the clip's own picture here, `layer(at)` elsewhere.

- `item.shader` paints a picture of its own: backgrounds, light, particles, waves, grids. `effect.add` with a program changes a clip: letters, shapes, footage. `item.range` with a program changes everything below it.
- Return `float4(color, p.layer.a)` to stay inside the clip's shape. To paint around it, give `reach` in px.
- `params` are read as `k.<name>` and keyed like any effect: `effect.1.<name>`. Key those rather than writing times into the code, so timing stays on the timeline.
- `effect.set` with `code` or `file` rewrites a slot and keeps its keys.
- Loops count to a number: `for (int i = 0; i < 8; i++)`. There is no `while`, no `#`, and no other memory. Sum moving things as formulas of `p.time`: a particle is a cell of a grid that `random` places and `p.time` moves.
- Motion that loops: use `p.time` only inside `sin` and `cos` of whole turns, or as a period of the noise.
- Wide soft light is what the `glow` and `gaussian_blur` effects are for; add them after the program instead of summing many samples.
- Look at frames close together, such as 0, 4, 8, 12, as well as spread out: one frame says nothing about speed.

Own transitions: lay the coming clip on the layer above, overlapping, and key a program on it from hidden to whole.
`float4 paint(Pixel p) { float n = fbm(p.uv * 6.0, int2(0), 4, p.seed) * 0.6 + p.uv.x * 0.4; float shown = smoothstep(n - 0.05, n + 0.05, k.t * 1.1 - 0.05); float ember = shown * (1.0 - shown) * 4.0; return float4(p.layer.rgb + float3(1.0, 0.45, 0.1) * ember, p.layer.a * shown); }`

A shine that passes over letters when `t` runs from 0 to 1:
`float4 paint(Pixel p) { float place = p.uv.x + p.uv.y * 0.25; float shine = smoothstep(0.12, 0.0, abs(place - lerp(-0.2, 1.45, k.t))); return float4(lerp(p.layer.rgb, float3(1.0), shine * 0.8), p.layer.a); }`

A calm ground for titles:
`float4 paint(Pixel p) { float2 q = p.at / p.size.y; float f = fbm(q * 2.0 + float2(p.time * 0.05, 0.0), int2(0), 5, p.seed); float3 c = blend(rgb(0x14213du), rgb(0x3a5a98u), f); return float4(c * (1.0 - 0.35 * length(p.uv - 0.5)), 1.0); }`

Everything there is:

```slang
{{shader_library}}
```

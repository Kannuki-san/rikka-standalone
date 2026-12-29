# Painting with code

`draw.shader` runs a program for every pixel of a layer: light, glow, gradients that follow a shape, fabric, sky, paper. Draw shapes with `draw.path` and color them with a program; do not trace shapes in code.

`float4 paint(Pixel p)` gives the new color of the pixel, straight alpha. Return `float4(color, p.layer.a)` to stay in the shape the layer holds. The selection limits it like any other paint.

`Surface surface(Pixel p)` is a material for `{{material_tool}}`: one function gives all maps, so what is a gap in the color is a gap in the height too. Work out a mask first (planks, cells, threads), then use it for color, height and roughness alike. For a seamless tile take every coordinate from `p.uv * n` and give the noise the period `int2(n)`, with whole `n`.

Numbers you may want to turn go into `params` and are read as `k.<name>`; changing them is quick, since nothing is compiled again. Loops count to a number: `for (int i = 0; i < 8; i++)`. There is no `while`, no `#`, and no other memory.

Looks
- Cel: `float light = lit(p.at, 60.0, float3(-0.5, -0.8, 0.6));` then `lerp(shade, base, cel(light, 0.1, 0.03))`. Take the shade from the base with a cooler hue and more saturation, never gray. Add `rim(relief(p.at, 60.0), 0.35)` on the lit side.
- Hair: put strands along the flow with `hair_shine`, one band of light across the head, darker at root and tip.
- Eyes: dark rim on top, light pool below, one hard and one soft highlight, each on a layer of its own.
- Painted thickly: paint the form in plain values first, with light, shade and reflected light. Duplicate it and run the strokes below over the copy: large strokes everywhere, small ones where there is detail, along the form. Lose edges where values meet, keep them hard at the focus.
- Watercolor: every shape on a layer of its own, light to dark, blend `multiply`, with the wash below; leave the paper white where the light is.
- Real: build roughness as carefully as color; wear on raised edges, dirt in gaps, three sizes of detail.

A sphere of light on any shape:
`float4 paint(Pixel p) { float l = lit(p.at, k.depth, float3(-0.6, -0.8, 0.7)); float3 base = rgb(0xffb38au); float3 c = lerp(base * float3(0.62, 0.5, 0.66), base, cel(l, 0.15, 0.04)); c += rim(relief(p.at, k.depth), 0.3) * 0.35 * step(0.0, l); return float4(c, p.layer.a); }`

A wash of watercolor over a filled shape, with an uneven rim, pools and paper; `wobble` 12 for small shapes, 60 for foliage:
`float4 paint(Pixel p) { float2 w = float2(fbm(p.at * 0.02, int2(0), 4, p.seed), fbm(p.at * 0.02, int2(0), 4, p.seed + 9u)) - 0.5; float2 q = p.at + w * k.wobble; float4 l = layer(q); float s = wash(edge(q), p.at, p.seed) * lerp(0.7, 1.25, paper(p.at, 1u)); float3 c = l.rgb * lerp(1.0, 0.8, fbm(p.at * 0.01, int2(0), 3, p.seed + 4u)); return float4(c, l.a * clamp(s, 0.0, 1.0)); }`

Brush strokes over a painted form; `size` 70, `along` the direction in radians:
`float4 paint(Pixel p) { float3 big = brushed(p.at, k.along, float2(k.size, k.size * 0.28), p.seed); float3 small = brushed(p.at, k.along + 0.5, float2(k.size * 0.45, k.size * 0.13), p.seed + 50u); float detail = smoothstep(0.03, 0.12, length(layer(big.xy).rgb - p.layer.rgb)); float3 s = lerp(big, small, step(0.5, detail)); float4 l = layer(s.xy); return float4(l.rgb * lerp(0.86, 1.14, s.z), l.a); }`

Everything there is:

```slang
{{shader_library}}
```

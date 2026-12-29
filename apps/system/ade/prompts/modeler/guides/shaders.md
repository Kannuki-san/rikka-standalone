# Painting a model with code

A `paint.layer` whose `content` or `mask` is {kind: "shader", code | file, params, seed} runs a program for every texel of the surface. It is layered, masked and blended like every other kind, and painted again when the model changes.

`float4 paint(Place p)` gives the color with its opacity; clear where the layer is not. As a mask, white shows.

`p.at` is the place on the model at rest, in metres: x to the figure's left, y up, z to the front. `p.normal` is where the surface looks, `p.openness` 0 in folds to 1 in the open, `p.curvature` 0 in creases, 0.5 flat, 1 on edges, `p.uv` the place in the UV map, `p.seed` the seed.

- Work in space: `noise(p.at / 0.002, p.seed)` has patches of 2 mm and no seam where the UV map is cut. Take `p.uv` only for weaves that follow a sleeve or a skirt.
- Several scales make it real: the large shape of the color, the wear where hands and edges rub (`p.curvature`, `p.openness`), then the grain.
- Paint `base-color`, `metallic-roughness` or `normal` alike through `slot`, with the same masks and seeds, so what is worn in one is worn in all.
- Skin: warm red where blood shows (cheeks, ears, knuckles, knees) as soft balls around places, pores only in roughness, never one flat color.
- Hair: `noise` stretched along the strand, dark at root and tip, one band of light at a height that bends with `p.normal`.
- Anime: two or three flat values split by `smoothstep` of `dot(p.normal, …)`, edges a little soft; keep light out of the picture where the material is `toon` and lights itself.
- Numbers to turn go into `params` and are read as `k.<name>`. Loops count to a number. There is no `while`, no `#`, no other memory, and `layer`, `edge`, `relief`, `lit` belong to flat pictures.

Worn leather:
`float4 paint(Place p) { float3 cell = cells(p.at / k.grain, p.seed); float crease = smoothstep(0.0, 0.25, cell.y); float worn = smoothstep(0.52, 0.7, p.curvature + 0.25 * (fbm(p.at / 0.03, 4, p.seed) - 0.5)); float3 base = blend(rgb(0x4a2a1au), rgb(0x6b3f26u), fbm(p.at / 0.08, 5, p.seed + 1u)); float3 c = base * lerp(0.75, 1.0, crease) * lerp(0.7, 1.0, p.openness); return float4(blend(c, rgb(0xb98a5eu), worn * 0.7), 1.0); }` with `grain` 0.0015

Everything there is:

```slang
{{shader_library}}
```

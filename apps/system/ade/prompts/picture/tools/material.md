+++
name = "Material"

[params]
name = "What it is, as a short file name."
code = "Slang with `Surface surface(Pixel p)`; the `shaders` guide has the language."
file = "A .slang file instead of `code`."
params = "Numbers the code reads as `k.<name>`."
seed = "`p.seed`, for another of its kind."
size = "Pixels per side, 64–4096; 1024 when omitted."
maps = "color, normal, height, roughness, metallic, orm (occlusion, roughness, metallic), emission. When omitted color, normal, orm and height."
folder = "Absolute folder for the pictures; the working folder when omitted."
+++

Makes a seamless material from one program, each map as a PNG, and shows it lit, twice each way, beside its maps. The reply tells whether it tiles. Calling it again with the same name replaces the maps. Use it for cloth, wood, metal, skin and other surfaces of 3D models; for a picture use `draw.shader`.

+++
name = "Export"

[params]
path = "Absolute path ending in .psd."
material = "The material whose picture is written."
slot = "Which picture of the `material`; base-color when omitted."
+++

Writes a material's picture as a .psd to paint on, with its UV map on a layer above. Overwrites a file at the path. Models themselves are only kept as .rk3d.

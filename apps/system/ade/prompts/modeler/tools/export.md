+++
name = "Export"

[params]
path = "Absolute path; the extension picks the format: .vrm, .pmx, .fbx, .glb, .gltf, .stl, or .unitypackage for VRChat."
outfit = "The outfit to export, or `body`; the default one when omitted. A .unitypackage holds all of them."
material = "Writes this material's picture instead, as a .psd to paint on, with its UV map on a layer above."
slot = "Which picture of the `material`; base-color when omitted."
+++

Writes a copy for other programs, with painted textures baked. The reply names what the format could not hold. Overwrites a file at the path.

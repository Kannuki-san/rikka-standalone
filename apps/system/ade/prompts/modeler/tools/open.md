+++
name = "Open"

[params]
path = "Absolute path of a .rk3d, or of a .vrm, .pmx, .fbx, .glb, .gltf, .blend, .stl or .unitypackage to take over."
outfit = "Puts the clothes of that file on the open model instead, as an outfit with this name."
discard = "Leaves the open model although it has no file yet."
salvage = "Opens what is left of a damaged .rk3d and lists what was lost. The file stays as it is."
+++

Opens a model with its history and answers like `{{model_tool}}`. Edits are written to the opened .rk3d at once; entry 0 or an earlier entry of its history brings the old state back. A model of another format stays as it is and needs `{{save_tool}}` with a `path`.

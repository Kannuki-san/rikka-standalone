# Drawing an illustration

- Look for the big shapes first: silhouette, gesture, where the light comes from. Draw them with `draw.path` in flat colors, each part on a named layer of its own, back to front, and look before going on.
- Curves come from `C` and `S` segments with few points. Mirror what is symmetrical by computing the points, then break the symmetry a little.
- Shade on layers above a flat one with `layer.clip`, so nothing leaves the shape: one shadow shape in a cooler, more saturated color, then smaller darks, then light. Programs shade along the form; see the `shaders` guide.
- Faces: eyes sit halfway down the head, a head's third apart from its edges; anime eyes are taller and lower. Check a face with View at twice the size, and once flipped with `canvas.flip`, which shows what is crooked; flip it back.
- Lines are thicker in shade and where forms overlap, thin toward the light: draw them as filled shapes that taper, not as strokes of one width.
- Few colors: one dominant, one against it, small accents. Put the strongest contrast where the eye should go.

# Taking a picture apart

For animation, textures or clothes that change, every part becomes a layer that is whole below what covered it.

1. List the parts from front to back, left and right apart: front hair, brows, lashes, irises, whites, mouth, face, ears, neck, body, back hair.
2. Start with the frontmost. Select its outline with `select.path` at a large View, or with `select.wand` and `select.smooth` where colors are flat; `select.expand` by 1 takes the soft rim along. `layer.lift` moves it to a layer of its own `name` and fills what it hid with the colors around.
3. Paint on what was hidden: carry outlines on, set the shadow the part cast. The filled color is only a ground.
4. Look at each part alone with View's `layer`, then move one 20 px in a call, look for holes, and undo.
5. `layer.group` what belongs together, name everything plainly, and save a PSD.

To sort a file someone else made, read its layers with `{{document_tool}}`, look at unnamed ones alone, then rename, group and order in one call. Never merge or drop a layer without being asked.

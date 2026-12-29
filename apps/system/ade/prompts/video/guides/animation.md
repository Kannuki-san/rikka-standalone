# Animation

`animate.key` sets `keys` [{`at`, `value`, `ease`}] on one property; `value` is a number, [x, y] or a color, the value there when omitted. `ease` shapes the change leaving the key: {{interpolations}} or an easing.

Properties: `position`, `anchor`, `zoom`, `aspect`, `rotation`, `opacity`, with 3D `depth`, `tilt_x`, `tilt_y`; shapes `width`, `height`, `corner`, `fill`, `stroke`, `stroke_width`; lines `end`, `stroke`, `stroke_width`; text `size`, `color`, `spacing`, `reveal`; sound `volume`, `pan`; cameras `interest`, `dolly`, `zoom`, `roll`, `pan`, `tilt`, `angle`; effect knobs `effect.<slot>.<setting>` such as `effect.1.radius`, and the `params` of a program alike.

`animate.preset`: `way` in or out takes {{animations}}; loop takes {{loops}}; `none` removes it. `length` 15 frames, or a loop's period; `strength` 100 is the kind's default; `direction` {{directions}}; `letters` animates text letter by letter, true or a delay in frames.

`animate.tween`: `on` keys every placement value at both ends, false flattens it at the playhead; `reverse` swaps the ends.

Easings: {{easings}}.

# Motion graphics

- One idea at a time: something arrives (8–15 frames), rests long enough to read twice, leaves faster than it came (5–8 frames).
- Nothing starts together: offset related items by 2–4 frames, in reading order. `letters` does it within a word.
- Arrivals ease out, departures ease in, moves on screen ease both ways; linear only for spins and scrolling. Let size, position and opacity end a few frames apart.
- Overlap: the next thing begins before the last one has settled, and moves in the same direction or out of the same shape.
- Give the ground a slow drift or a program, so no frame stands dead still; keep it darker and softer than what is read.
- Keep to a grid, two sizes of type, three colors. Cut on the beat with the times `beats` gives.
- Judge a move by View at 3 or 4 neighbouring frames, then the whole by a `count` of 12.

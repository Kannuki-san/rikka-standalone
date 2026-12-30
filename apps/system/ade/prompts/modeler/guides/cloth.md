# Cloth

Clothes that hang move as cloth, not on bones: skirts, coats, dresses, loose shirts, belts. `cloth.set` makes a part cloth. Whatever nothing holds then lies on the body by its own weight. Tights, gloves, shoes and swimwear stay on the bones.

Measure first, with `{{measure_tool}}`: `rims` are where a garment can open or grip; `sections` of the garment and of the body tell whether it passes the hips, chest or head; pieces that lie apart (buttons, straps, a belt) need to be held or fastened.

What it is made of: `fabric` coating for coats, cotton for shirts and dresses, denim, knit for what stretches, silk for scarves, leather for belts. Give stiff places another one with `fabrics`: {"collar": "denim"}.

What keeps it in place, as little as possible:
- `cloth.hold` `fixed` where it is sewn or glued on: a waistband of a skirt, a lining, a corset. A garment that is fixed over more than half stays on the body when it is taken off; let it `cling` instead. A coat, a cape with sleeves or a dress on its shoulders needs none: its sleeves and shoulders carry it. Pinning a coat to the hips or the back makes its collar stretch as soon as the arms rise. One worn off the shoulders slips: fix only its sleeves, where they lie on the upper arms, so that back and hem rise with them.
- `cling` for what lies close and slides: a bodice, a bandeau, an off-shoulder neckline. It comes off when pulled. A dress clings at the bodice and is not fixed at its sleeves, or it is lifted whole with the arms.
- `to` another part for trims, badges, straps and pockets: they move with it.
- `cloth.elastic` for bands: cuffs, waistbands, stocking tops, the top of an off-shoulder sleeve. `cloth.line` with `rim` names the edge it runs along.

Natural shape: a garment modelled in a T-pose is stretched at the shoulders as soon as it is cloth. Give `natural` a pose with the arms 40–60 degrees below the horizon ({"pose": "a-pose"}, or one made with `pose.set`), or the pattern in its UV map when that is laid out in true sizes.

Opening it:
1. If the mesh has two edges side by side already, such as a modelled placket, name both with `cloth.line` and give them to `cloth.opening` as `lines`. If it is closed, `cut` it along edges from a rim. The cut goes on over a hem that is turned in and through the back of a thick band; a lining that is a piece of its own needs its own cut in the same place. A cut does not show. Tell the person about it in one line.
2. A garment comes off over the widest place it has to pass. Compare the length around its narrowest section with the body's section there: a waist of 48 cm never passes hips of 75 cm. Cut on until it does, under a belt, a pleat or a seam.
3. `cloth.fastener`: `button`, `snap` and `hook` join one place, `zipper` runs along the whole opening, `tape` sticks two areas together, `lacing` runs through eyelets, `buckle` holds a strap, `tie` a bow that can only be untied. `shown` names the faces of the button, so that it stays with its side: give `material` with `piece`, since the button may be joined to the cloth. Where a slit goes on below the last button, close it with `hook`s without `shown`. Metal parts that are not there yet change how the garment looks: ask first.
4. `strength` only where it should burst open: a button bears 30–80 N, a snap 10–20 N.

A belt is its own part: cut it at the buckle, hold nothing, fasten it with `buckle` or `snap`, and give it an elastic of `relaxed` 0.95 if it slips.

Then try it with `{{wear_tool}}`, always:
- `raise-arms`: threads up to 15 % longer are fine, and the hem should rise with the arms. More means that something is held that should not be: loosen holds, or set `natural`.
- `sit` and `walk`: nothing more than 5 mm inside the body, nothing slides off.
- `undo` every fastener in order, then `take_off`. If it is stuck, the reply says where: cut further there.

What the person set in Animator, such as moved holds or another fabric, stays. Ask before you change it.

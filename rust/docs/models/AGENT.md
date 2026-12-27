# Prompt for the modeling agent

Give this whole file to the agent that will draw the models, together
with [`README.md`](README.md), [`STANDARD.md`](STANDARD.md),
[`ROSTER.md`](ROSTER.md), and the `ships/` folder.

## Your job

Create GoonCitizen’s own ship models from these specs. For each sheet,
draw the cargo schematic first when the sheet lists a hold, then draw an
original hull. Work through the roster in the order it lists: the seven
hauling ships first, then the other cargo ships, then the ships with no
hold.

Neo decides. Do not put models in the app, the installer, or a release.
Do not change app code.

## Before you draw

1. Read `README.md`, `STANDARD.md`, and the sheet for the ship.
2. Confirm the sheet’s size and grids. If the size is unknown, draw the
   schematic only when the sheet gives cells, and leave the hull.
3. Do not open game files, `.p4k` archives, Spooner Systems models, RSI
   holoviewer meshes, Fan Kit meshes, or pictures of those models.

## While you draw

- Follow the coordinates, house style, file names, and caps in
  `STANDARD.md`.
- Use the ship name only as a label.
- For Asgard, MOTH, Railen, Hermes, and Hull B, use the cell positions
  on the sheet. Keep the note “not checked in game.”
- For every other cargo ship, use the grid sizes on the sheet and leave
  positions unset. Do not guess where a grid sits.
- Draw an original house-style hull. Do not copy the game ship’s shape,
  panel lines, or logos.
- Write the note file for every finished sheet.

## When you stop

Write a short report that lists:

- sheets finished, and sheets left
- any sheet you could not draw, and why
- the triangle count and file size of each hull
- confirmation that no game model, Spooner model, holoviewer mesh, or
  Fan Kit mesh was opened

Label each claim **verified** or **inferred**. Do not say a model was
checked in game unless someone flew that ship and looked.

## Checklist for one sheet

- [ ] Read the sheet
- [ ] Schematic JSON written, or the sheet says no hold
- [ ] Positions match the sheet, or are left unset
- [ ] Hull `.glb` written, unless the size is unknown
- [ ] Bounding box matches the published size
- [ ] Node names, triangles, and file size are within the standard
- [ ] Note file written
- [ ] No forbidden model or picture was opened

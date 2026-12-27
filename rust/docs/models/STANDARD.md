# Modeling standard

*For every ship in [`ROSTER.md`](ROSTER.md). Read [`README.md`](README.md)
first.*

## Two products, in this order

1. **Cargo schematic**, for every ship whose sheet lists a hold. Grids,
   the cargo opening, and the largest box each grid accepts. Ships with
   no hold skip this step. The sheet says “no hold.”
2. **Original hull**, for every ship on the roster. A low-poly original
   shape sized to the published length, beam, and height. When the ship
   has a hold, the cargo schematic sits inside the hull.

Finish the schematic for a ship before starting its hull. Do not start
the hull while the published size is unknown. The sheet says so.

## Coordinates

These match the cargo layout code in
[`../../crates/gc-cargo/src/layouts.rs`](../../crates/gc-cargo/src/layouts.rs).

| Axis | Meaning |
|---|---|
| `x` | Across the ship, from the port side toward starboard |
| `y` | Up, from the lowest deck or the bottom of the hull |
| `z` | Along the ship, from the stern toward the bow |

- 1 cell = 1 SCU box = 1.25 m.
- Schematic positions are in cells. Hull positions are in metres.
- A grid’s `x`, `y`, `z` is the corner nearest port, the deck, and the
  stern.
- Always name bow, stern, port, starboard, and up on the finished view.
  When the ship has a hold, also name the cargo opening.

The hull’s bounding box must match the published size on the sheet:
length along `z`, beam along `x`, height along `y`. A tolerance of
0.25 m is allowed. If the sheet says the size is unknown, do not invent
metres.

## House style

The hull is an original shape in one shared style. It is a label for the
ship, not a copy of the game model.

- Build it from simple solids: boxes, wedges, and cylinders.
- Use flat colours. No image textures. No logos, no manufacturer marks,
  no copied panel lines.
- Suggested colours, which a later viewer may change: hull `#6E8499`,
  cargo opening `#F2F2F2`, hold volume `#9BB7C9` at low opacity.
- If the sheet says the ship has a hold, use the Transporter family.
  Otherwise pick the house family from the role on the sheet. Then fit
  the published size. The family is a drawing choice, not a picture of
  the game ship.

| Role on the sheet | House family |
|---|---|
| Combat, competition, starter | Short body, narrow nose, small wings or fins |
| Transporter, transport | Long body with a clear hold block |
| Industrial | Body with an open frame or a tool block |
| Exploration, multi-role, support | Mid-length body, hold block only if the sheet lists a hold |
| Ground, or a gravlev craft | Low body, wheels or pads as simple blocks |
| Destroyer, or length 80 m or more | Long body, keep the triangle cap below |
| Role missing | Plain body that fills the published size |

Do not look at the game ship to “correct” the silhouette. If two ships
share a sheet, draw one hull and list every class name on it.

## Cargo schematic file

Write one JSON file per sheet:

`models-out/schematics/<sheet-id>.json`

`<sheet-id>` is the sheet file name without `.md`.

```json
{
  "sheetId": "ANVL_Asgard",
  "classNames": ["ANVL_Asgard"],
  "cellMetres": 1.25,
  "ramp": "stern",
  "placement": "ours",
  "checkedInGame": false,
  "grids": [
    {
      "w": 5,
      "l": 9,
      "h": 4,
      "x": 0,
      "y": 0,
      "z": 0,
      "maxBox": 32,
      "note": "the hold, from the rear ramp forward"
    }
  ],
  "note": "Original schematic. Ship name used only as a label. Not checked in game."
}
```

`ramp` is one of: `stern`, `bow`, `port`, `starboard`, `outside`,
`unknown`.

`placement` is one of:

- `ours`: cell positions from our own layout. Still not checked in game.
- `sizes-only`: grid sizes are known, and `x`, `y`, `z` stay `null`
  until someone places them. Do not invent positions.
- `none`: no hold. `grids` is an empty list.

When a shared sheet lists different grids for different class names,
write one schematic file per class name, and name the file with that
class name.

## Hull file

Write one glTF binary file per sheet:

`models-out/hulls/<sheet-id>.glb`

Named parts, as node names:

- `hull`
- `cargo_opening` (omit when the sheet says no hold)
- `hold` (the hold volume; omit when the sheet says no hold)

Load one ship at a time in any later viewer. Caps, so the app can stay
near its memory target:

| Published length | Triangles at most | File size at most |
|---|---|---|
| Under 15 m, or size unknown and later filled under 15 m | 1,500 | 300 KB |
| 15 m up to 40 m | 3,500 | 700 KB |
| 40 m up to 80 m | 6,000 | 1.2 MB |
| 80 m or more | 8,000 | 2 MB |

Count triangles on the `hull` node. The hold volume may add at most
200 triangles.

Put a short note beside each file, in `models-out/notes/<sheet-id>.txt`:

```
Original work by GoonCitizen. Ship name used only as a label.
Not checked in game. Not a game model.
```

## Checks before a sheet is done

- The schematic JSON matches the sheet: same grids, same `maxBox`, same
  placement label.
- Our five layouts keep the cell positions on the sheet.
- A sizes-only schematic has `null` positions.
- The hull bounding box matches the published size, within 0.25 m.
- Node names, triangle count, and file size meet this standard.
- The note file is present.
- No game file, Spooner file, holoviewer mesh, or Fan Kit mesh was
  opened while drawing.

## Out of scope for the modeling agent

- Changing app code, the installer, or a release.
- Adding the models to the repository until Neo says the files may be
  kept there. Until then, `models-out/` stays off the public branch.
- Drawing a ship whose size is unknown. Leave that hull until a source
  gives length, beam, and height.

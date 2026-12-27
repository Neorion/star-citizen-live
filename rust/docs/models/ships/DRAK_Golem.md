# Golem

Sheet id: `DRAK_Golem`.

## Facts

- Class names on this sheet: `DRAK_Golem`, `DRAK_Golem_OX`, `DRAK_Golem_BTALA`, `DRAK_Golem_Collector_Indust`.
- These class names share one published size and one base name. Draw one hull. **Inferred** grouping from the wiki list.
- Maker: Drake Interplanetary.
- Kind: ship. Role: Industrial.
- Length 15.5 m, beam 7 m, height 5 m. **Verified** as the wiki list's published size on 2026-12-26, game version 4.10.3. Not measured in game by us.
- Source of the facts: api.star-citizen.wiki, read 2026-12-26. Credit that list. No image copied.

## Cargo schematic

### `DRAK_Golem`

No hold.

### `DRAK_Golem_OX`

Hold: 64 SCU. Placement: `sizes-only`. Where each grid sits is unknown. Ramp: `unknown`.

Grid sizes from the wiki list, turned into cells the same way the cargo code does (metres divided by 1.25, rounded). **Verified** as that list on 2026-12-26. Not checked in game.

| Grid | Across | Along | Up | SCU | Largest box | External |
|---|---|---|---|---|---|---|
| 1 | 4 | 8 | 2 | 64 | 1 | yes |

Leave `x`, `y`, and `z` unset. Do not place these grids side by side in the model file. The app may show them side by side on screen; that screen layout is a guess, and the model spec does not copy it.

### `DRAK_Golem_BTALA`

No hold.

### `DRAK_Golem_Collector_Indust`

No hold.

## Original hull

Draw one original house-style hull for this sheet. Fit length 15.5 m, beam 7 m, height 5 m.
The ship has a hold. Add the named parts `cargo_opening` and `hold`. If placement is `sizes-only`, the hold volume may fill the published size only as a plain block, and the grids stay unplaced in the schematic file.

House family: this ship has a hold, so use the Transporter family in `STANDARD.md`, even when the list role says `Industrial`.

## Labels

- Name, class name, role, size, hold, and grid sizes: read from the wiki list on 2026-12-26. Treat the list values as **verified** for that list, and as **not checked in game** by us.
- Hull shape: not drawn yet. When drawn, it is original house-style work.
- Not checked in game.

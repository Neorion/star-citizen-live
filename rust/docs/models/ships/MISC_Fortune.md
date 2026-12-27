# MISC Fortune

Sheet id: `MISC_Fortune`.

## Facts

- Class names on this sheet: `MISC_Fortune`, `MISC_Fortune_Collector_Industrial`.
- These class names share one published size and one base name. Draw one hull. **Inferred** grouping from the wiki list.
- Maker: Musashi Industrial and Starflight Concern.
- Kind: ship. Role: Industrial.
- Length 26.5 m, beam 16.5 m, height 8 m. **Verified** as the wiki list's published size on 2026-12-26, game version 4.10.3. Not measured in game by us.
- Source of the facts: api.star-citizen.wiki, read 2026-12-26. Credit that list. No image copied.

## Cargo schematic

### `MISC_Fortune`

Hold: 16 SCU. Placement: `sizes-only`. Where each grid sits is unknown. Ramp: `unknown`.

Grid sizes from the wiki list, turned into cells the same way the cargo code does (metres divided by 1.25, rounded). **Verified** as that list on 2026-12-26. Not checked in game.

| Grid | Across | Along | Up | SCU | Largest box | External |
|---|---|---|---|---|---|---|
| 1 | 2 | 2 | 1 | 4 | 1 | no |
| 2 | 2 | 3 | 1 | 6 | 1 | yes |
| 3 | 2 | 3 | 1 | 6 | 1 | yes |

Leave `x`, `y`, and `z` unset. Do not place these grids side by side in the model file. The app may show them side by side on screen; that screen layout is a guess, and the model spec does not copy it.

### `MISC_Fortune_Collector_Industrial`

Hold: 16 SCU. Placement: `sizes-only`. Where each grid sits is unknown. Ramp: `unknown`.

Grid sizes from the wiki list, turned into cells the same way the cargo code does (metres divided by 1.25, rounded). **Verified** as that list on 2026-12-26. Not checked in game.

| Grid | Across | Along | Up | SCU | Largest box | External |
|---|---|---|---|---|---|---|
| 1 | 2 | 2 | 1 | 4 | 1 | no |
| 2 | 2 | 3 | 1 | 6 | 1 | yes |
| 3 | 2 | 3 | 1 | 6 | 1 | yes |

Leave `x`, `y`, and `z` unset. Do not place these grids side by side in the model file. The app may show them side by side on screen; that screen layout is a guess, and the model spec does not copy it.

## Original hull

Draw one original house-style hull for this sheet. Fit length 26.5 m, beam 16.5 m, height 8 m.
The ship has a hold. Add the named parts `cargo_opening` and `hold`. If placement is `sizes-only`, the hold volume may fill the published size only as a plain block, and the grids stay unplaced in the schematic file.

House family: this ship has a hold, so use the Transporter family in `STANDARD.md`, even when the list role says `Industrial`.

## Labels

- Name, class name, role, size, hold, and grid sizes: read from the wiki list on 2026-12-26. Treat the list values as **verified** for that list, and as **not checked in game** by us.
- Hull shape: not drawn yet. When drawn, it is original house-style work.
- Not checked in game.

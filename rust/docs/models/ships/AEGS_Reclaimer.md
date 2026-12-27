# Reclaimer

Sheet id: `AEGS_Reclaimer`.

## Facts

- Class names on this sheet: `AEGS_Reclaimer`, `AEGS_Reclaimer_Showdown`.
- These class names share one published size and one base name. Draw one hull. **Inferred** grouping from the wiki list.
- Maker: Aegis Dynamics.
- Kind: ship. Role: Industrial.
- Length 160 m, beam 120 m, height 55 m. **Verified** as the wiki list's published size on 2026-12-26, game version 4.10.3. Not measured in game by us.
- Source of the facts: api.star-citizen.wiki, read 2026-12-26. Credit that list. No image copied.

## Cargo schematic

### `AEGS_Reclaimer`

Hold: 420 SCU. Placement: `sizes-only`. Where each grid sits is unknown. Ramp: `unknown`.

Grid sizes from the wiki list, turned into cells the same way the cargo code does (metres divided by 1.25, rounded). **Verified** as that list on 2026-12-26. Not checked in game.

| Grid | Across | Along | Up | SCU | Largest box | External |
|---|---|---|---|---|---|---|
| 1 | 3 | 2 | 3 | 18 | 8 | no |
| 2 | 3 | 2 | 3 | 18 | 8 | no |
| 3 | 3 | 2 | 3 | 18 | 8 | no |
| 4 | 3 | 2 | 3 | 18 | 8 | no |
| 5 | 3 | 3 | 3 | 27 | 8 | no |
| 6 | 3 | 3 | 3 | 27 | 8 | no |
| 7 | 3 | 3 | 3 | 27 | 8 | no |
| 8 | 3 | 3 | 3 | 27 | 8 | no |
| 9 | 7 | 5 | 2 | 70 | 2 | no |
| 10 | 7 | 5 | 2 | 70 | 2 | no |
| 11 | 5 | 5 | 2 | 50 | 2 | no |
| 12 | 5 | 5 | 2 | 50 | 2 | no |

Leave `x`, `y`, and `z` unset. Do not place these grids side by side in the model file. The app may show them side by side on screen; that screen layout is a guess, and the model spec does not copy it.

### `AEGS_Reclaimer_Showdown`

Hold: 420 SCU. Placement: `sizes-only`. Where each grid sits is unknown. Ramp: `unknown`.

Grid sizes from the wiki list, turned into cells the same way the cargo code does (metres divided by 1.25, rounded). **Verified** as that list on 2026-12-26. Not checked in game.

| Grid | Across | Along | Up | SCU | Largest box | External |
|---|---|---|---|---|---|---|
| 1 | 3 | 2 | 3 | 18 | 8 | no |
| 2 | 3 | 2 | 3 | 18 | 8 | no |
| 3 | 3 | 2 | 3 | 18 | 8 | no |
| 4 | 3 | 2 | 3 | 18 | 8 | no |
| 5 | 3 | 3 | 3 | 27 | 8 | no |
| 6 | 3 | 3 | 3 | 27 | 8 | no |
| 7 | 3 | 3 | 3 | 27 | 8 | no |
| 8 | 3 | 3 | 3 | 27 | 8 | no |
| 9 | 7 | 5 | 2 | 70 | 2 | no |
| 10 | 7 | 5 | 2 | 70 | 2 | no |
| 11 | 5 | 5 | 2 | 50 | 2 | no |
| 12 | 5 | 5 | 2 | 50 | 2 | no |

Leave `x`, `y`, and `z` unset. Do not place these grids side by side in the model file. The app may show them side by side on screen; that screen layout is a guess, and the model spec does not copy it.

## Original hull

Draw one original house-style hull for this sheet. Fit length 160 m, beam 120 m, height 55 m.
The ship has a hold. Add the named parts `cargo_opening` and `hold`. If placement is `sizes-only`, the hold volume may fill the published size only as a plain block, and the grids stay unplaced in the schematic file.

House family: this ship has a hold, so use the Transporter family in `STANDARD.md`, even when the list role says `Industrial`.

## Labels

- Name, class name, role, size, hold, and grid sizes: read from the wiki list on 2026-12-26. Treat the list values as **verified** for that list, and as **not checked in game** by us.
- Hull shape: not drawn yet. When drawn, it is original house-style work.
- Not checked in game.

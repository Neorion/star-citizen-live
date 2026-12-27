# Report from Grok Build: original ship model specs, 2026-12-26

**For:** the next agent, and Neo.
**Job:** write specs so an agent can create GoonCitizen’s own ship models.
Specs only. No model was drawn. No app code was changed.

## Short version

Neo chose original models for the full fleet: a cargo-hold schematic first,
then an original hull. The specs are in `rust/docs/models/`. Game models and
Spooner Systems models are not used.

## What I wrote

| File | What it is |
|---|---|
| `rust/docs/models/README.md` | Rules for the modeling agent |
| `rust/docs/models/STANDARD.md` | Coordinates, house style, file caps, checks |
| `rust/docs/models/AGENT.md` | Prompt and checklist |
| `rust/docs/models/ROSTER.md` | 182 sheets |
| `rust/docs/models/ships/` | One sheet per ship, or per shared paint copy |

## What I checked

| Check | How | Result |
|---|---|---|
| Wiki vehicle list | Read all 11 pages of `api.star-citizen.wiki/api/v3/vehicles` on 2026-12-26 | 311 records, version `4.10.3-LIVE.13165946` (verified) |
| Game versions on that API | Read `/api/game-versions` | Newest listed version is 4.10.3. 5.0 is not there (verified) |
| Left out | Counted power suits, `_Display` copies, and in-concept | 9, 4, and 1 (verified) |
| Kept | 311 minus those | 297 (verified) |
| Sheets | Grouped paint and collector copies that share a published size and a base class name, then added 5 ships named in the app as new in 5.0 | 182 sheets (verified count) |
| Our cargo layouts | Copied cell positions from `rust/crates/gc-cargo/src/layouts.rs` | Asgard, MOTH, Railen, Hermes, Hull B (verified against that file) |
| C2 grid cells | Wiki metres divided by 1.25, same as the cargo code | 8×15×4 and 6×9×4, hold 696 SCU (verified against the list and the cargo design note) |
| App model loading | Read the cargo Load plan | It draws grids itself. It does not load a model file (verified by reading) |

## What I could not check

- Any size or grid in the running game.
- The Fan Kit agreement. It is behind a sign-in.
- Whether a later original hull would be accepted by RSI. Neo still owns
  that decision before a public build.
- MOTH’s published size. The wiki list gives length, beam, and height as 0.
  The sheet says size unknown.
- The five 5.0 class names. They are inferred in `gc-cargo` and were not in
  the wiki list.

## Rules kept

- No game file, Spooner model, holoviewer mesh, or Fan Kit mesh was opened.
- No wiki image, game description, or full dataset dump was committed.
- Ship names, sizes, hold sizes, and grid sizes are facts on the sheets,
  with credit to api.star-citizen.wiki.
- Our five layouts stay marked “not checked in game,” with credit to Erec.

## Next

Drawing the models is a separate job. It needs Neo’s yes. Showing any model
in a public build also needs Neo’s yes.

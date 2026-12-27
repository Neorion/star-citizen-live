# Original ship models: specs for the next agent

*Written 2026-12-26. Specs only. No model has been drawn yet, and the app
does not load these files.*

Neo asked for GoonCitizen’s own ship models, instead of models taken from
the game. He chose the full flyable fleet, and two steps for each ship: a
cargo-hold schematic first, then an original hull.

This folder is the brief for the agent that will draw those models.

## Read in this order

1. This file: the rules.
2. [`STANDARD.md`](STANDARD.md): coordinates, files, house style, and the
   checks a finished model must pass.
3. [`AGENT.md`](AGENT.md): the prompt and the checklist for the modeling
   agent.
4. [`ROSTER.md`](ROSTER.md): every ship in the set.
5. The sheet for that ship in [`ships/`](ships/).

## Rules

- Do not open game files, `.p4k` archives, Spooner Systems `.glb` files,
  RSI holoviewer meshes, or Fan Kit meshes. Do not trace pictures of those
  models.
- Ship names, class names, published length, beam and height, hold size,
  and cargo-grid sizes may be used as facts. Credit
  `api.star-citizen.wiki` where those facts came from that list.
- Do not copy wiki images, game descriptions, or a dumped copy of the wiki
  dataset into this repository. The app already keeps that dataset off the
  built-in copy, because no redistribution grant was found
  ([`../../DECISIONS.md`](../../DECISIONS.md), 2026-12-18).
- Each model is an original drawing in the house style in `STANDARD.md`:
  simple solids and flat colours. Do not copy panel lines, logos, or the
  game ship’s hull shape.
- Label every claim **verified** (a check showed it) or **inferred**
  (read, worked out, or not yet checked). Our five cargo layouts stay
  marked “not checked in game.”
- Do not put models in the app, the installer, or a release. Neo decides
  that later. A new mesh is not permission to ship a lookalike of a game
  hull. The hulls are original house-style shapes. Neo still owns the
  licence decision before any model is shown in a public build.

## What the app does today

The cargo Load plan draws grids and boxes with the app’s own painter in
[`../../crates/gc-cargo/src/ui/hold3d.rs`](../../crates/gc-cargo/src/ui/hold3d.rs).
It does not load a 3D model file. These specs describe the files a later
viewer can load. Wiring that viewer is a separate job, and it needs Neo’s
yes.

## Where the numbers come from

The ship list was read from the Star Citizen Wiki API on 2026-12-26.
**Verified:** 311 vehicle records, game version `4.10.3-LIVE.13165946`.
Star Citizen 5.0 is not in that API yet (**verified:**
`/api/game-versions` lists versions through 4.10.3 only).

The roster keeps flyable ships, ground vehicles, and small craft. It
leaves out power suits, showroom `_Display` copies, and the in-concept
Javelin. Paint and collector copies that share one published size, and
whose class name is the base name plus a suffix, share one sheet.

Five ships named in the app as new in 5.0 are on the roster with size
unknown: M60, Raptor, Pelican, MFC, and HM6 Auxilia. Their class names
are inferred in [`../../crates/gc-cargo/src/ships.rs`](../../crates/gc-cargo/src/ships.rs)
and were not in the wiki list.

## Our cargo layouts

Five ships have a layout we wrote ourselves, in
[`../../crates/gc-cargo/src/layouts.rs`](../../crates/gc-cargo/src/layouts.rs):
Asgard, MOTH, Railen, Hermes, and Hull B. Those cell positions are on
the ship sheets. They were read from Erec’s Cargo Grid Reference Guide
(5.0 community fork). Credit Erec. No image was copied. Each is marked
“not checked in game.” Railen, and the place of the Hull B’s four sets,
are rough guesses.

Other cargo ships list grid sizes only. Where each grid sits is marked
unknown until someone checks it. A ship with no cargo gets a one-line
“no hold” note on its sheet.

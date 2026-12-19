# Cargo load planner: one joined-up design

Status: agreed direction from Neo, 2026-12-18. Nothing here is built yet unless
`PICKUP.md` says so. Every session working on ships, routes, travel times or the
load planner builds against this note, so the pieces feed each other instead of
ending up as orphaned features.

## The chain

Each step feeds the next and shows up in the Cargo tab Neo already uses.

1. **Ship.** Which ship the cargo goes in.
2. **Contracts.** Cargo, SCU per stop, pickups and drop-offs (already built: log,
   screenshots, typed-in amounts).
3. **Route order.** The order of stops, so we know what comes off first.
4. **Load plan.** Where each contract's boxes go on the ship's grids.
5. **Live run.** Pickups and deliveries from the log move the plan along.

## Data rule (Neo, 2026-12-18)

Use online data when it can be reached, keep a copy on Neo's PC, ship a built-in
starting copy as fallback, and learn from his own log on top. Never one path only.
Show on screen where each value came from (online, built-in, your log, typed,
screenshot). **No extraction from the game's `.p4k` files** (Neo is cautious about
it). Check the licence before building any outside data into the app.

## 1. Ships and grids

Verified in Neo's logs (4.5 to 5.0, read-only scan, 2026-12-18):

- The ship he pilots is named when he leaves the pilot seat:
  `CVehicleMovementBase::ClearDriver: Local client node [..] releasing control token for '<MODEL>_<id>' [<id>]`
  and on every quantum target selection (`<MODEL>_<id>[<id>]|CSCItemNavigation::OnPlayerSelectedQuantumTarget`).
  No "boarded" line exists, so the ship is known a little after he starts flying.
- `SetVehicleSpawningInformations - VehicleEntityId: [<id>]` (4.10 and later) marks
  ships he spawned himself; join on the entity id. A hint only.
- Riding as crew on someone else's ship leaves **no** line: the Cargo tab needs an
  "I'm crewing a: [ship]" picker, remembered per session.

Ship and grid data: Star Citizen Wiki API v3,
`https://api.star-citizen.wiki/api/v3/vehicles?filter[class_name]=<MODEL>`, keyed by
the same model names the log uses, no key needed (verified). `cargo_capacity` is
the hold size; `cargo_grids[]` gives each grid's `width`, `height`, `length` in
metres (divide by 1.25 for cells), `scu`, `max_scu_box`. Example: C2 Hercules grid 1
is 8 × 15 × 4 cells (480 SCU), grid 2 is 6 × 9 × 4 (216 SCU). Responses are large
(about 500 KB a ship): keep only the cargo fields. Licence not yet confirmed: record
it before bundling a built-in copy. UEX vehicles (`scu` only) is a fallback.
**Ship data (L1, Neo 2026-12-18): "no lets get the loadouts from online and leave
an option to change them in the app."** Online first for any ship (hold size and
each grid's size), kept on his PC; the built-in hold sizes stay as the offline
fallback; a ship with no layout of ours gets one built from the online grid sizes,
placed side by side and labelled "placement guessed". He can change the hold size
(per ship), each grid's size, placement and loading side in the app; his changes
are saved on his PC and win over online data until he resets them. Sources on
screen: online, saved copy, built into the app, changed by you.

Grid **placement** (front or back, deck, side, which face the ramp is on) exists in
no machine-readable source. Erec's Cargo Grid Reference Guide (and its 5.0
community fork) draws it as pictures, usually viewed from the rear ramp (Ironclad
loads from the front); no licence stated. We write **our own** short layout
description per ship by reading those pictures, credit Erec, copy no images, mark
each layout "not checked in game", and let Neo correct it in the app (saved on his
PC). A ship with no layout still works, with grids side by side and "bow unknown".

Box sizes in cells (wiki, verified): 1 SCU 1×1×1, 2 SCU 2×1×1, 8 SCU 2×2×2,
16 SCU 4×2×2, 24 SCU 6×2×2, 32 SCU 8×2×2. The 4 SCU shape is unconfirmed. RSI
design notes: a box stacks only where it sits fully on the box below.

## 2. Route order

A route strip in the Cargo tab: stops left to right, what to pick up and drop at
each, a hold bar between stops against the ship's capacity, drag to reorder, stops
in the same area grouped. It works with no distance data at all. Its order is the
drop order the load plan uses.

## 3. Travel times (learned)

Verified in Neo's logs: `Player Selected Quantum Target` (destination as an internal
id such as `rs_ext_pyro3_leo`), `Calculate Route ... Projected Start Location is
<origin>`, and `Quantum Drive Arrived - Arrived at Final Destination`, all with the
ship id. No distance or ETA is logged; the game star map's travel time is not in
the log. Selection-to-arrival time per trip overestimates (it includes the time
before he engages), so keep the middle value of several trips per origin and
destination pair. Seed: a small built-in table of destination ids to place names and
rough times (UEX distances plus the wiki quantum-travel formula if licences allow),
replaced by his own timed trips as he flies. Label each time "estimate" or "yours".
Later this suggests the stop order itself.

**Built 2026-12-18 (crate `gc-travel`; details and the pairing rule in
`DECISIONS.md`).** Learns trips from the live log and, once, from every
saved log; keeps them in `data_dir/travel/trips.json` on Neo's PC. The page
is Cargo > More > Travel times. Read-only check on his logs: 1,034 trips over
531 pairs (verified). Not built: the seed. No source we may use gives times
(the wiki page has no formula any more; UEX gives distances only, keyed by its
own terminal numbers), so nothing is built in, and unflown pairs show no time.

How the route strip and stop-order suggestions call it (`gc_travel`):

```rust
let travel: gc_travel::TravelHandle = gc_travel::install(data_dir, &mut obs, &mut r);
// origin: a start as the game names it in the route line ("Checkmate",
//         "Seraphim Station", "Stanton System"), any case.
// destination: the game's id ("rs_ext_pyro3_leo") or its readable name
//         ("Orbituary", "Monox"), any case.
match travel.estimate("Checkmate", "Orbituary") {
    Some(e) => { /* e.secs, e.source (Yours or Estimate), e.trips */ }
    None => { /* no time known: show none */ }
}
```

Today `gc_app::assemble` keeps no handle (the page holds its own). The route
work keeps the handle `install` returns and passes it to the Cargo screen.
Matching caveats for that work:
- Starts are names at the game's level of detail: a planet ("Crusader"), a
  station ("Checkmate") or a whole system ("Nyx System").
- Contract place names may differ from both. `store::dest_matches` and
  `store::start_matches` also take the game's long forms listed in the
  `gc_travel::names` aliases ("Endgame at the L3 Lagrange of Pyro VI"), whole
  names only. 11 of 12 of Neo's board place names match (2026-12-18).
- "Stanton Gateway" is two places (one in Nyx, one in Pyro); a start of that
  name cannot be told apart.
- Every rest stop is one id (`ObjectContainer_RestStop`), so trips to rest
  stops are only learned when the target was a `LOC_RR_S<n>_L<n>` point.

## 4. Load plan and 3D view

- Drawn **inside the app** (the window uses OpenGL through egui's glow backend, so a
  custom 3D paint callback is possible), not a web page. A richer ship viewer could
  later be a page served by the app's own local web server (`gc-server`). Use no
  CIG ship models.
- Grids in 3D with height, rotatable; drag a block to move it.
- Bow, stern, ramp, port, starboard and up are always marked.
- Suggested placement: last drop-off deepest (furthest from the ramp), first
  drop-off by the ramp; stacks follow the full-footprint rule; boxes no bigger than
  the grid's `max_scu_box`.
- A 1-SCU gap around each contract's load, with a "tight load" switch per contract
  or for the whole ship.
- If it does not fit, say so and suggest what to leave for a second trip.
- Colour boxes by commodity type (waste, metals, gases, food, medical and so on),
  with the contract shown by outline and label. Avoid the colours already taken:
  violet = from a screenshot, amber = needs you.

## 5. Live run

As the log records pickups and deliveries: the Fly view's next stop says what to
unload and where ("the blue block by the ramp"), Plan cards say where each
contract's cargo sits ("Grid 1, rear left"), delivered blocks clear.

## 5.0 freight elevator candidates (U1, 2026-12-18; not wired)

Read only on Neo's logs: 10 logs on 5.0 (builds 13119881 and 13468618) and
150 on 4.10.0. Counts are lines (verified); what a line means is inferred
from its text and team tags. Neo had run no 5.0 contract yet, so none of
this is wired into the Cargo board.

| Line | Shape (placeholders) | 4.10 | 5.0 | What it is |
|---|---|---|---|---|
| `<CSCLoadingPlatformManager::OnLoadingPlatformStateChanged>` | `Loading Platform Manager [LoadingPlatformManager_FreightElevator_<hangar>_<place>] Platform state changed to <state>` | 11,812 freight-elevator state changes | 294 | **The freight elevator itself** (team tag `[Cargo]`). States seen: OpenIdle, ClosedIdle, LoweringPlatform, RaisingPlatform, OpeningFrontGate, ClosingFrontGate (both); OpeningLoadingGate, ClosingLoadingGate, ObstructedAtFrontGateClose (4.10 only so far). Names the hangar size and place (`..._HangarXL_Nyx`), not the player or the cargo |
| `<Player entered carriage>` / `<Player exited carriage>` | `[TRANSPORT] Player <name>[<id>] entered this carriage, which is NOT authoritative` | 251 / 250 | 5 / 5 | Trams, lifts and elevator cars (`[TRANSPORT]`). Not new in 5.0, and it names other players too, so never store the name |
| `<Claim request sent>` / `<RmTokenResponseClaim>` | `Sending claim request [<id>] to server for entitlement [urn:sc:…]` / `Received claim response [<id>] from server, result: Success` | 0 / 0 | 4 / 4 | **Ship insurance claim** (`[Insurance][Entitlement][ASOP]`), not cargo. A candidate for Fleets and the last-ship-location item |
| `<Deliver request sent>` / `<RmTokenResponseDeliver>` | `Sending deliver request [<id>] to server for entitlement [urn:sc:…]` / `Received deliver response [<id>] …` | 0 / 0 | 2 / 2 | **Ship delivered to a hangar** from the ship terminal (ASOP), not cargo. Same use as above |
| `<CWarehouseManager::PlayerExitedLocation>` | `[Error] … Called on [non-server]` | 12 | 6 | A warehouse (`[Cargo]`) client-side error when leaving a place. No cargo data |

What one 5.0 hauling session must show before anything is wired:

1. The 4.10 contract lines still appear unchanged: `Contract Accepted:`,
   `<ObjectiveUpserted>` with `objective_id pickup_` / dropoff, the
   "N SCU of …" notification and `<EndMission>` with `Complete`. Re-run
   `cargo run -p gc-cargo --example rule_check -- "<LIVE folder>"` and
   `--example check_logs`.
2. A drop-off at a freight elevator: the platform states above around the
   delivery, and whether one elevator cycle (lowering, open, closing,
   raising) completes **several** contracts' drop-offs within seconds
   (several dropoff objectives `COMPLETED` close together). That is the
   "several deliveries at once" change in the patch notes.
3. Whether any new line names the SCU or commodity moved by the elevator
   or warehouse (none does in the logs so far).
4. One 5.0 contract screenshot from Medal, for the screenshot reader.

## Build order

1. Ships and grids: ship from the log, crew picker, hold size filled in, grid data
   (online, kept on his PC, built-in copy), our layouts for his first ships, layout
   correction in the app.
2. Route strip.
3. Load planner in 3D.
4. Live link (Fly unload prompts, Plan card positions, blocks clearing).
5. Learned travel times feeding stop-order suggestions (its log-learning part can be
   built in parallel with 1 to 4, since it touches different code).

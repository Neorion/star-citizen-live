# Decisions

Newest first. "Open" items wait for Neo.

## Decided

- **2026-12-18 Ship data: online first, built-in fallback, your changes win
  (answers L1, replaces the entry below).** Neo's words: "no lets get the
  loadouts from online and leave an option to change them in the app."
  - **Online:** hold size and each grid's size (metres / 1.25 = cells) come
    from Star Citizen Wiki API v3 for any ship the log names or he picks,
    kept in `cargo/ships.json` and fetched again after 30 days. This was
    already built in step 1; unchanged.
  - **Built-in kept:** the table of hold sizes (seven ships) stays as the
    fallback with no network and no saved copy. The removal recorded below
    is not done.
  - **Layout from online sizes:** a ship with no layout of ours gets the
    online grids side by side from the port side, loading from the rear
    (built in step 1). Its label is now "layout from online sizes,
    placement guessed (online …)" or "(saved copy …, fetched <date>)".
  - **His changes win until reset:**
    - Hold size: typed with a ship known, it is now kept for that ship
      (`holds` in `cargo/ships.json`), labelled "<ship>'s hold, changed by
      you; the ship's is N SCU, <source>", and "Use ship's hold" resets
      it. Typed with no ship known, it stays the one setting it was
      ("typed in"). Before this, one typed number applied to every ship.
    - Grid sizes, placement and largest box: "Correct the layout" (step
      1), saved in `cargo/layouts.json`, "layout changed by you" (was
      "corrected by you"). The reset button says "Back to our layout" or,
      for a ship with none of ours, "Back to online sizes".
    - Loading side: "Correct the layout" now has a "Loads from" column per
      grid. It writes the same choice as "Grid N loads from" in the Load
      plan view (`sides` in `cargo/loadplan.json`), so the two never
      disagree; a change plans that ship again.
  - Proof: 4 new egui_kittest tests (hold kept per ship and reset; typing
    the hold with a ship known; a ship with no layout of ours gets one
    from online sizes; loading side set in "Correct the layout" shows in
    the Load plan view and is kept after a restart). **Not verified:** the
    real app, and how close the guessed placement is for any ship.

- **2026-12-18 Hold sizes: online only for now (answers L1).** Replaced
  by the entry above the same day: the built-in table is kept. Neo's words:
  "yes, fetch hold sizes online only for now". Hold sizes come from the
  Star Citizen Wiki fetch, kept on this PC in `cargo/ships.json`; the
  built-in table of hold sizes for his hauling ships is to be dropped, so
  with no network and no saved copy the hold size is typed or left empty.
  "For now" means this can be revisited (for example once the wiki data's
  licence is clear). Recorded as a docs-only change: the built-in table is
  still in `gc-cargo` until a separate code change removes it.

- **2026-12-18 Travel times: board place names match the learned trips.**
  Asked by the load-planner work (its route strip matches names whole,
  ignoring case). Checked read-only on the test app's board places: 6 of
  12 matched before, 11 of 12 after.
  - **Names from the game's own text** (new kind "game text"). Contract and
    objective lines in Neo's logs name stations with their point, for
    example "Deliver N SCU of Waste to Endgame at the L3 Lagrange of Pyro
    VI". The quantum id names the same point (`rs_ext_pyro6_l3`). Added
    this way:
    - Endgame (`rs_ext_pyro6_l3`)
    - Megumi Refueling (`rs_ext_pyro6_l5`)
    - Rod's Fuel 'N Supplies (`rs_ext_pyro5_l4`)
    Upgraded to "game text":
    - Checkmate (`rs_ext_pyro2_l4`)
    - Gaslight (`rs_ext_pyro5_l2`)
    - Ruin Station (`rs_ext_pyro6_leo`, "above Pyro VI")
    - Orbituary (`rs_ext_pyro3_leo`, "above Pyro III")
  - **Long forms** ("Ruin Station above Pyro VI") are a short alias list in
    `gc_travel::names`. They are matched whole, never in part, both as
    destination and as start.
  - **Corrected:** `rs_ext_nyx-castra_jp1` and `rs_ext_nyx-pyro_jp1` are now
    "Nyx - Castra Jump Point" and "Nyx - Pyro Jump Point", as the game's
    objective text names them and the ids spell them. The earlier gateway
    names were guesses.
  - **Still unmatched or uncertain:**
    - "Endgame at the L3 Lagrange of Pyro VI": named, but no timed trip yet.
    - "Starlight Service Station": known as a start only; which quantum id
      it is, is not certain from the logs.
    - "Stanton Gateway": the game uses it for a station in both Nyx and
      Pyro, so a start of that name mixes the two.
  - Proof: 32 tests (`cargo test -p gc-travel`), gc-cargo tests pass,
    clippy and fmt clean; `scan --labels` run read-only (verified on Neo's
    PC).

- **2026-12-18 Load plan: load from any side (answers L3).** Neo's words:
  "give an option to load from any direction, the ironclad and railen load
  uniquely". Each grid now has a loading side: the ship's ramp by default
  (stern gives rear, bow gives front, a side door gives that side; external
  and unknown count from the rear as before), or one Neo picks in the Load
  plan view ("Grid N loads from": rear, front, port, starboard, top,
  below). The pick is kept per ship model in `cargo/loadplan.json` on this
  PC, and that ship is planned again when it changes. The planner puts the
  first drop-off nearest each grid's loading side and the last furthest
  from it; from the top the bottom layer is deepest; from below the top
  layer is deepest and the grid fills from its top face down (each box
  against the grid's top or a full box above). **That last rule is our
  assumption, not checked in game.** An arrow marked "LOAD Grid N" points
  into each grid that has its own side, screen readers hear "Grid N loads
  from the …", and the where-words say "by the loading side (…)" near it.
  The packing still starts from the deep end (the rest of L3 was not asked
  about). Proof: 2 unit tests (each side; top and below), 1 egui_kittest
  test (switch grid 1 to the front, plan follows, choice kept after a
  restart). **Not verified:** the Ironclad and Railen sides in game (Neo
  to set them; the Ironclad has no layout of ours yet, so it needs the
  online grids or his correction first).

- **2026-12-18 Cargo load planner: travel times on the route strip**
  (agent's shape, for Neo to review). The route strip now shows, between
  each pair of stops, the time `gc-travel` learned for that leg ("→ 1 min
  47 s, yours"; "estimate" if one ever comes from a downloaded file) or "no
  time yet"; never a made-up value. A line sums the known legs and says
  how many have no time and are not counted. **Name matching rule:** a
  board place label matches when it equals, ignoring case, the game's
  start name in the route line, or a destination's id or its readable
  name from `gc_travel::names` (with or without the part in brackets).
  Nothing looser. Places matching no flown trip are listed on screen as
  unmatched ("never flown from or to there, or the log names it
  differently"). **Suggest order** tries every order of the areas (up to 8;
  stops in an area stay together in their suggested order), keeps only
  orders with every pickup before its drop-offs and, when a hold size is
  known, the known SCU aboard never over it, and picks the one with the
  fewest legs without a time, then the least known time. Unknown legs are
  counted, not guessed. It is shown as a proposal ("Suggested: A → B →
  C. Known travel 6 min 47 s instead of …"); only "Use this order" replaces
  the player's order, which then sets the load plan's drop order. If
  nothing is better it says so. The Cargo tab now gets the travel handle
  from `gc_app::assemble` (travel is installed first); `gc-cargo` depends
  on `gc-travel`. Code: `src/legs.rs` (6 unit tests), `src/ui/strip.rs`.
  Proof: 3 egui_kittest tests with real `gc-travel` trip stores (leg times
  and unmatched list; suggestion stays a proposal until Use, then the load
  plan's drop stops follow; nothing known says so). **Not verified:** in
  the real app, and how many of Neo's board place names match the travel
  names on his own logs (stations the names table lacks will show as
  unmatched).

- **2026-12-18 Cargo load planner, step 4: live link** (agent's shape,
  for Neo to review). The Fly view's next-stop card now says what to
  unload there and where it sits, one line per parcel the load plan
  placed ("Unload block A (gases, cyan): Grid 1, front, centre"). Each open
  contract's Plan card details add "Cargo sits: block B (metals, blue),
  Grid 1, …". A delivered or ended contract drops out of the plan and its
  blocks clear; every other block keeps its place (the plan file keeps
  them). Code: `src/ui/load.rs` (`block_words`, `unload_lines`, `sits`),
  `src/ui.rs` (next-stop card, card details). Proof: 3 egui_kittest tests
  (unload line on Fly, "Cargo sits" on both Plan cards, a completed
  contract clears its boxes and the iron keeps its exact boxes in
  `loadplan.json`). **Not verified:** in the real app or the game. Lines
  show only for cargo with a known amount and a ship with grids.

- **2026-12-18 Cargo load planner, step 3: load plan in 3D** (agent's
  shape, for Neo to review). A new Cargo view, "Load plan", shows the route
  strip, then the ship's grids in 3D with a suggested place for every open
  drop-off whose amount is known. Rules: the last drop-off goes deepest
  (away from the ramp or door), the first nearest it; a box stacks only on a
  full footprint below; no box is bigger than the grid's largest box; a
  one-box gap is kept around each contract's load unless "Tight load" is on
  for that contract or for the whole ship. A box that does not fit is split
  into smaller boxes and tried again; what still does not fit is reported
  ("Does not fit: N SCU has no room. Leave <contract> (N SCU) for a second
  trip."), first-drop contracts named first. Bow, stern, port, starboard, up
  and the ramp, door or "loaded from outside" are always marked; an unknown
  ramp shows "BOW? (unknown)". Colours group commodities (metals, gases,
  food, medical, minerals, chemicals, waste, other) and skip violet (the
  screenshot colour) and amber (the "needs you" colour); contracts are
  letters A, B, C in the view and a key with where each one sits ("Grid 1,
  by the ramp (rear), port side"). Drag empty space to turn the view, the
  wheel to zoom, a box to move it; a moved box stays put. The plan is kept
  in `cargo/loadplan.json` on this PC (mission ids and grid positions, no
  names), so delivering one contract clears only its own boxes.
  **Change from the brief:** the brief said a glow paint callback; the
  view is drawn with egui's own shapes after a small 3D projection done on
  the processor (hold sizes are tens of boxes, so this is cheap). That
  keeps it working on every renderer and lets the screen tests see it; the
  marks are also given to screen readers in words. Code: `src/loadplan.rs`
  (planner, 10 unit tests), `src/ui/hold3d.rs` (projection and drawing,
  3 tests), `src/ui/load.rs` (the view). Proof: 3 egui_kittest tests
  (fits and says where, does not fit and says what to leave, no ship).
  **Not verified:** on screen in the real app (needs a CI build), the feel
  of turning and dragging, and any layout against the game. The plan
  assumes every open cargo is aboard at once and packs from the deep end,
  so in a mostly empty hold even the first drop sits deep (see L3).

- **2026-12-18 Cargo load planner, step 2: route strip** (agent's shape,
  for Neo to review). At the top of the Fly view, "Route order": each open
  place left to right with what to pick up and drop there, a small hold bar
  after each stop ("16 / 180", amber and "over the hold" past the hold
  size, "+N unknown" for amounts not known), and stops in one area (planet
  or moon) framed together under its name. "Aboard" first: cargo of
  contracts with no open pickup.
  - **Order.** Suggested: one area at a time in the board's planet order,
    and within that a place whose drop-offs' pickups are all done or
    earlier comes first. No distances (step 5 learns travel times; they do
    not feed the order yet). Neo's own order: drag a stop's card onto
    another, or Earlier and Later; saved in the preference
    `cargo.stopOrder` (place labels), "Back to the suggested order". A
    drop-off placed before its pickup is flagged "! Drops X before its
    pickup". The strip's order is the drop order the load plan will use.
  - **Where.** Fly view only: on Plan and By location it took the room
    three older screen tests need for their cards (agent's choice).
  - The Earlier and Later buttons sit outside the drag handle: inside it,
    egui's drag area took the press (found by a screen test).
  - Proof: 3 new unit and 2 new screen tests; `cargo test -p gc-cargo`
    passes, clippy and fmt clean (verified on Neo's PC). Dragging itself is
    not tested (the screen tests press Earlier and Later); not seen in the
    running app.

- **2026-12-18 Cargo load planner, step 1: ships and grids** (design:
  `docs/cargo-load-planner.md`). Built while Neo was away, so the shape is
  the agent's for him to review.
  - **Which ship.** Read from the raw log line in `gc-cargo` (not
    `gc-parse`, which stays matching upstream): the pilot-seat release
    (`ClearDriver ... releasing control token for '<MODEL>_<id>'`) and the
    quantum target line (`<MODEL>_<id>[<id>]|CSCItemNavigation::OnPlayerSelectedQuantumTarget`).
    Live log only. The entity id is dropped at once; `cargo/ships.json`
    keeps class names only (tested). "I'm crewing a: [ship]" picks a ship
    for one game launch (it clears when the game starts again).
  - **Hold size.** "Ship hold (SCU)" now shows the ship's hold when Neo has
    typed none, with its source ("Asgard's hold, built into the app" or
    "online (star-citizen.wiki)" or "saved copy ..., fetched <date>"). A
    typed value is never overwritten; when it differs from the ship's, the
    tab says so and offers "Use ship's hold".
  - **Licence of the wiki data (checked 2026-12-18).** The Star Citizen Wiki
    API's code is MIT (its GitHub README and LICENSE). Its vehicle data
    comes from `scunpacked-data`, unpacked from the game files by a third
    party; the README says to "verify licensing independently". No grant to
    redistribute was found. So **no copy of the wiki's data is built in**:
    the app fetches it online (one HTTPS GET per ship, the class name only,
    20 s timeout, 8 MiB cap, not in Offline Mode), keeps the cargo fields in
    `cargo/ships.json`, and refetches after 30 days. Built in instead: a
    table of hold sizes for Neo's hauling ships (one public number per
    ship, checked against the wiki; agent's judgement that single numbers
    are facts, not a copy of the dataset; Neo may say otherwise).
  - **Neo's hauling ships** (read-only count of `ClearDriver` lines in his
    657 logs, 2026-12-18): Asgard 325, MOTH 129, Railen 126, Hermes 85,
    Hull B 75 (then Constellation Mk V Centaurus 62). Our own layout
    descriptions for those five are in `src/layouts.rs`, read from the
    5.0 community fork of Erec's Cargo Grid Reference Guide (GitHub
    `frosty024/Cargo_Grid_Reference_Guide`, no licence stated; credit Erec;
    no image copied; the PDF was rendered only on Neo's PC to read it).
    Each is marked "not checked in game". Railen and the place of the Hull
    B's four sets are rough guesses. Where Erec's drawn box sizes disagree
    with the wiki's `max_scu_box` (Asgard 32 vs 16, MOTH 24 vs 8, Hermes 32
    vs 1), our layout uses Erec's and says so; Neo can correct it.
  - **Correct the layout** (in the tab): ramp face, and each grid's size,
    place (cells: across from port, up, along from the stern), largest box
    and a note. Saved in `cargo/layouts.json`, "corrected by you", with
    "Back to our layout". A ship with no layout shows its online grids side
    by side, "bow unknown".
  - Proof: 10 new unit tests and 7 new screen tests (`tests/load_screen.rs`,
    with a fake fetcher, so the tests never go online); `cargo test -p
    gc-cargo` passes, clippy and fmt clean (verified on Neo's PC). The Cargo
    screen tests now use a 1100 px high window (the ship line takes one
    row). Not seen in the running app; the real wiki fetch was tried by
    hand with curl only.
- **2026-12-18 Travel times learned from the log (cargo planner step 5).**
  New crate `gc-travel`, its own observer `travel`; gc-parse unchanged.
  Opened from the Cargo tab: More > Travel times (route `/travel-times`).
  - **Lines read (verified in Neo's logs, 4.5 to 5.0):** "Player Selected
    Quantum Target - Local" (destination id), "Calculate Route ... Projected
    Start Location is <origin> for route to destination <dest>" (start, as a
    readable name) and "Quantum Drive Arrived - Arrived at Final
    Destination", each with the ship. No distance, spool or travel time is
    logged.
  - **Pairing rule.** A selection opens a trip for its ship; a newer
    selection by the same ship replaces it. The start is the route line for
    that ship and destination within 10 seconds of the selection. The ship's
    next arrival closes it. Kept only when the destination is one fixed place,
    the start is known and is not the destination, and the time is 5 seconds
    to 30 minutes. Nothing carries from one log file to the next. Times
    include spool and lining up, so they run long; each pair shows the middle
    value (median) and the fastest.
  - **Not learned:** party members, dynamic nav points, mission beacons,
    parked-ship markers, ids that are only a number, and
    `ObjectContainer_RestStop`. That last id is the same for every rest stop,
    so a time to it says nothing about which one. It is the most-picked
    destination in Neo's logs (689 picks), so most rest-stop trips are lost
    unless the target is picked as a `LOC_RR_S<n>_L<n>` point.
  - **Names.** A built-in table of 61 ids, each marked "the name is in the
    id", "from public game lists" or "inferred from your logs" (none checked
    in game). Other ids are tidied (`rs_ext_pyro5_l4` becomes "PYR5 L4
    station") and shown as "(unnamed)".
  - **Storage.** `data_dir/travel/trips.json` on Neo's PC: arrival time,
    start, destination id, seconds, ship model. No ship id, player or path.
    Re-reading logs never counts a trip twice (key: arrival time and
    destination). The page reads every saved log once by itself the first
    time it opens.
  - **Estimates (seed): none built in.** Checked online 2026-12-18. The UEX
    API page says "You're welcome to use the UEX API in any project", but
    `terminals_distances` gives distance in gigametres only, and needs UEX's
    own terminal numbers for both ends. Nothing maps those to the log's ids
    yet. The Star Citizen Wiki (CC BY-SA 4.0) "Quantum travel" page now
    redirects to "Quantum drive" and gives no time formula, drive speeds or
    spool times. So no sourced way turns a distance into seconds, and the
    app shows no time rather than a made-up one. The lookup reads
    `data_dir/travel/seed.json` (start, destination, seconds, source) if one
    is ever placed there, and labels those times "estimate". Wiki API v3:
    no licence found on its pages.
  - **Interface for route work:** `TravelHandle::estimate(origin,
    destination) -> Option<Estimate { secs, source: Yours | Estimate,
    trips }>` (see `docs/cargo-load-planner.md` section 3).
  - **Checked read-only on Neo's logs (2026-12-18, `cargo run -p gc-travel
    --example scan`):** 657 log files gave 1,034 trips over 531 pairs; 364
    of those pairs have a named destination. Left out: 800 arrivals at
    places that are not fixed, 1 implausible time. Top pairs: Crusader to
    `rs_ext_cru-leo1` (19 trips, middle 39 s), Nyx System to
    `levski_all-001` (17, 1 min 47 s), Pyro System to `rs_ext_pyro2_l4`
    (17, 1 min 44 s).
  - Proof: 29 unit and screen tests (`cargo test -p gc-travel`), clippy and
    fmt clean (verified on Neo's PC). Not seen in the running app.

- **2026-12-18 Cargo: estimate the panel's edge when TRACK is missed.** Neo's
  words: "yes add the share button fallback." When the Windows reader drops
  the word TRACK but reads SHARE beside Abandon, the panel's right edge is
  taken as 8.5 text heights past the end of SHARE (measured on his 5120 px
  screenshots). Every other check (height, shape, objectives inside) still
  applies; with neither button read there is still no picture. Risk: an
  UNTRACK button is wider, so the crop may end a few pixels short.
  - Proof: the panel test now expects the estimated edge and no picture
    without SHARE; `cargo test -p gc-cargo` 125 unit, 56 + 6 screen tests
    pass (two runs), clippy and fmt clean. Read-only run on Neo's newest
    screenshots: 13 of 13 contracts now have a panel (was 12), and the
    148 SCU one shows the whole panel with no chat (verified by eye).

- **2026-12-18 Cargo: zoom in the enlarged screenshot.** Neo's words: "we
  need a zoom function for the whole screen screenshot, its really small"
  (his screenshots are 5120x1440). The enlarged view now uses about 95% of
  the window. Mouse wheel zooms about the pointer, drag pans, double-click
  toggles Fit and 100%; buttons Fit, 100%, Zoom in, Zoom out, and "Zoom to
  contract panel" when a draft's panel was found; keys + - 0 and arrows.
  100% is one original screenshot pixel per screen point. Limits: Fit to
  400%; the picture cannot be dragged out of view. Pure maths in
  `ui/zoom.rs` with unit tests.
  - **Panel not cut out (read-only check, not changed).** On one of Neo's
    screenshots Windows OCR drops the TRACK button word every time, so
    `panel_rect` gives up. 12 of 13 recent contract screens were cut out.
    Proposed for Neo: when TRACK is missing but SHARE is read, estimate the
    right edge from SHARE (about 8.5 text heights). Waiting on his choice.
  - Proof: 5 new unit and 2 new screen tests; `cargo test -p gc-cargo`
    125 unit, 56 + 6 screen tests pass (five runs), clippy and fmt clean
    (verified on Neo's PC). Not seen at his window size.

- **2026-12-18 Cargo: typed amounts are kept, and everything a screenshot
  filled is violet.** Neo's words: "I assume it will write the SCU in also?
  It can highlight where things have been updated using screenshots as a
  seperate color". Screenshot fills already wrote the SCU the log lacks.
  - **Fix.** A fill used to overwrite an amount Neo typed in himself. Now a
    typed amount stays (same rule as places: fill only what is missing). When
    the screenshot disagrees, the stop shows amber "! Screenshot shows N SCU"
    with "Use screenshot amount" (undoable). A typed amount that matches
    stays "typed in". A log amount still wins over both.
  - **One violet mark.** Pickup, drop-off names, cargo and amounts a
    screenshot filled are violet with words on the Plan card (compact line
    and open card), By location and Fly; a key "Violet: filled from your
    contract screenshots" shows on Plan and By location when relevant.
    Screenshots do not feed the Game contracts tab, so nothing there.
    Board version 10.
  - Proof: 3 new unit and 4 new screen tests; `cargo test -p gc-cargo`
    120 unit, 54 + 6 screen tests pass (five runs), clippy and fmt clean
    (verified on Neo's PC). Not seen in the running app.

- **2026-12-18 Cargo: a linked screenshot names the pickup; Neo: a
  screenshot never replaces a log pickup.** From Neo's test: "when I tie a
  contract screenshot to a log entry, the log entry from location does not
  update". Cause: a fill only taught the place table the pickup name at one
  pickup position; it never set the contract's pickup, which the Plan card
  and Fly read. Two-pickup contracts learned nothing.
  - **Neo's decision (2026-12-18, his word: "No").** A screenshot fills a
    pickup the log lacks and never replaces one the log gives. A later log
    line naming the pickup replaces the screenshot's. Undo takes it back.
  - **Built.** The pickup from the screenshot shows on Plan, Fly and By
    location with "from screenshot". Titles in the "A > B" form give
    pickup A and drop-off B, and `<EMn>` markup is removed from titles
    (the Game contracts tab also lost the word and the Rep tag before).
    Contracts with several pickups: every "Collect ... from <place>" line
    is read; views show "N pickups" with the list; positions are named only
    when the counts match, no line was cut and the place table does not
    disagree. Board version 9.
  - **Checked read-only on Neo's newest 80 screenshots:** 13 contracts read,
    pickup lists came through; two cut Collect lines were flagged and used
    for nothing.
  - **Not done.** Contracts filled before this change are not re-read (their
    screenshots are marked as read); a Resync fixes the "A > B" one.
  - **Still ignored on the contract screen, for Neo** (35 screens checked):
    reward in aUEC (read on 26, commas sometimes read as dots: trust it?),
    "Contracted by" (35 of 35), container size limit (27), the game's
    debug contract name (14, would be a strong match key), fuller place
    names in the description (34). Deadline read only as "N/A"; no
    on-screen contract id seen.
  - Proof: 10 new unit and 3 new screen tests; `cargo test -p gc-cargo`
    117 unit, 50 + 6 screen tests pass (five runs), clippy and fmt clean
    (verified on Neo's PC). Not seen in the running app.

- **2026-12-18 Cargo: show the whole screenshot.** Neo's words: "build the
  screenshot enlarge button". In the enlarged contract picture (drafts and
  filled cards), "Show the whole screenshot" shows the original screen
  fitted to the window and "Show the contract panel" goes back; a draft
  with no found panel offers it beside its note. Shown inside the app, not
  in another program (no new library, nothing launched). Decoded on a
  helper thread, scaled to at most 2560 px wide, one held at a time and
  dropped on close. Greyed out when the file has gone, or for contracts
  filled before this change.
  - **Privacy.** The whole screenshot can show chat and other players'
    names: shown only on this PC on request, never stored or copied. A
    filled contract now keeps the full path of its source screenshot
    (`Mission.shot_source`) in the board file in the app's data folder;
    that path never goes in the repo. Board version 8.
  - Proof: 3 new unit and 3 new screen tests; `cargo test -p gc-cargo`
    107 unit, 47 + 6 screen tests pass (five runs), clippy and fmt clean
    (verified on Neo's PC). Not seen on a real screenshot.

- **2026-12-18 Cargo: see the screenshot while matching it by hand.** From
  Neo's Red Wind test, his words: "I think we need the ability to see the
  cropped screenshot when manually tying contracts to screenshots." Until now
  the contract panel was cut out only after a fill.
  - Each draft's panel is now cut in memory on a helper thread as soon as
    the draft exists (at most 10 at a time; the next is cut when one is
    filled or skipped). A thumbnail shows beside the draft in "From your
    screenshots", on every card marked "Could be this one", and beside
    "Fill in"; a click enlarges it (Close or Escape). Nothing is written
    to disk until a fill. A draft whose panel was not found says "No
    picture: the contract panel could not be found on this screenshot".
  - Not built: an "Open screenshot" button (the app has no action for
    opening a local file).
  - Three screen tests now settle over fixed frames after folder reads (the
    same kind of flakiness as `c793aa0`).
  - Proof: 1 new unit and 3 new screen tests; `cargo test -p gc-cargo`
    104 unit, 44 + 6 screen tests pass, clippy and fmt clean (verified on
    Neo's PC, five runs). Not seen on a real 5120x1440 screenshot.

- **2026-12-17 Game contracts tab: every contract type from the log.** Neo's
  words: "shubin and cleanair contracts can go onto the general contracts.
  work that". Built while he was away, so the shape below is the agent's
  choice for him to review.
  - **Name.** "Game contracts" (screen id `game-contracts`, order 58, after
    Cargo), because the app already has a "Contracts" tab for player-posted
    contracts. One constant (`contracts::ui::TITLE`) if Neo wants another.
  - **Where.** A module inside `gc-cargo` (`src/contracts/`), installed by
    `gc_cargo::install`, so the main app did not change. `gc-parse` did not
    change: new details are read from the raw line.
  - **What it lists.** Every contract seen live in this game launch, every
    family, CleanAir and Shubin included; hauling ones carry "On the Cargo
    board". Saved in `contracts/board.json` in the data folder; a new launch
    keeps open contracts as "carried over" and drops finished ones.
  - **Per contract.** Title, family, client, difficulty and system (the last
    three read from names: inferred, labelled so), offered Rep and [BP]
    (offered, never earned), objectives with their states, accepted and
    ended times, outcome. Payout is not in the log and the empty tab says so.
  - **Screen.** The Cargo card pieces: compact two-line cards that open to
    the objective list, "Compact | Full" (`contracts.density`), Active and
    "Done this session", family filter chips (`contracts.filter`), "Fix by
    hand" (Mark done, Mark abandoned, Reopen, Remove, Restore, Undo).
  - **Log lines checked (read-only on Neo's logs, verified by counting).**
    Accept, New Objective, Contract Complete/Failed and Objective Withdrawn
    carry the mission id on the same line; Objective Complete/Failed do not
    (not used: the objective-state line gives the same thing).
  - **Not done.** No Resync on this tab yet; the family mapping is a first
    cut ("Hauling" and "Delivery" are separate chips).
  - **Test fix.** Folder watching (`61929c8`) made two screenshot screen
    tests fail now and then on a busy PC; tests of the button now run with
    watching off unless they ask for it.
  - Proof: 15 new unit and 6 new screen tests; `cargo test -p gc-cargo`
    passed 3 times in a row (103 unit, 41 + 6 screen), clippy and fmt clean
    (verified on Neo's PC). Not seen on screen.

- **2026-12-17 Cargo: By location and Fly rows match the new cards (H10), and
  a survey of other contract types.** Built while Neo was away.
  - **Rows.** Amounts sit at the right with the cards' source tags ("typed
    in" grey, "from screenshot" violet, none for the log); a stop with no
    amount shows amber "! SCU not in the log" with "Type in SCU" on the same
    line; long names are cut with the full name on hover; below 520 px the
    amount moves to a second line so nothing leaves the window. The old full
    sentences stay as each row's accessible label. Proof: 5 new screen tests
    (including 420 and 600 px windows); 88 unit and 41 screen tests pass,
    clippy and fmt clean (verified on Neo's PC). Not seen on screen.
  - **Other contract types in the log (read-only survey of Neo's logs,
    January to December 2026, builds 4.5 to 5.0; counts verified).** Every
    family has the same lines: accept with title and offered Rep, objective
    texts and states, end with outcome. 2,491 missions; outcomes known for
    1,509. Not in the log: payout, Rep earned, kill counts, most place names.
    So a general Contracts tab can list title, family, difficulty, system,
    objectives, times and outcome from the log alone; payout needs
    screenshots. Not built: it needs Neo's design choices.
  - **Open for Neo.** The CleanAir family (about 550 contracts in his logs)
    and Shubin mining deliveries use drop-off markers like hauling, but the
    game files them under other types, so the Cargo board takes no route
    detail from them. They mix plain deliveries (medical supplies, cryopods)
    with gather-then-deliver work; which belong on the Cargo board is his
    call.

- **2026-12-17 Cargo: read new screenshots automatically (H5, folder watching).**
  Third step of the screenshot plan Neo approved; built while he was away
  (his words, relayed: "carry on with as many features in order as possible").
  - **What it does.** While the Cargo tab is open, the chosen folder is
    checked every 5 seconds. A screenshot that was not there at the last
    check and has stopped changing (same size twice, untouched for 2 s) starts
    the same read as the button, so it shows up as a draft about 5 to 10
    seconds after it is saved. Nothing is filled without the player's press.
  - **Setting.** More > "Read new screenshots automatically"
    (`cargo.shotWatch`, on unless switched off). A quiet line says it is
    watching. A folder that cannot be opened is said once and watching stops
    until the folder is chosen again.
  - **Cost.** Only a file listing every 5 s; screenshots already present when
    the tab opens are left to the button. Non-contract screenshots are
    remembered once read; unclear or unmatched contract screenshots are read
    again when a new one arrives (about 0.4 s each, inferred from the trial).
  - Proof: 1 new unit and 4 new screen tests; `cargo test -p gc-cargo` 88
    unit and 36 screen tests pass, clippy and fmt clean (verified on Neo's
    PC). Not verified: the running app, and whether checks continue while
    the window is minimized or the game has focus (if not, new screenshots
    are picked up when the tab is next looked at).

- **2026-12-17 Safe time math in six timers (O8).** Low-hanging item done while Neo
  was away (his words, relayed: "work the low hanging fruit items"). Six "time
  left = delay - waited" sums now saturate at zero instead of being able to
  crash if their guard ever changed. No visible change. Proof: fmt, clippy and
  tests clean for gc-screens-fleets, gc-screens-places, gc-ledger and
  gc-screens-local (one new test). The voice view change is checked by GitHub
  only. Seen in passing: `my_logs_lists_the_fixture_files` in gc-screens-local
  fails on Neo's PC with or without this change (it passes on GitHub; not
  looked into).

- **2026-12-17 Cargo: compact cards, screenshots matched together, and a
  picture of the contract.** Neo approved the design after a review panel
  (a design reviewer reading this code, and a look at community hauling
  and mission tools plus the published "Impeccable" design guidance,
  Apache-2.0, ideas only). Built by sub-agents, checked and merged here.
  - **Compact cards (Neo: "it will become harder to get quick
    information").** Plan cards are two lines by default: status shape,
    contract type, volume with its source ("typed in", "from
    screenshot"), pickup to first stop "+N", cargo, a stop meter. A click
    opens all of today's detail. "Compact | Full" is remembered
    (`cargo.density`). Done contracts are one-line rows. The "Type in
    SCU" button no longer wraps onto its own row.
  - **Colour with meaning (Neo: "the same drab color").** Cards stay
    neutral; colour only on the status shape, column title and stop
    meter, always with a shape or words: Accepted grey, Carrying blue,
    Partly delivered teal, Done green and dimmed, amber only for "needs
    you", a new violet (`theme::SHOT`) for anything read from a
    screenshot. No side stripes, fills or glows (Neo's choice).
  - **Screenshots matched together.** All drafts are matched at once: a
    screenshot that pins one contract takes it out of the others'
    choices; one place name means one position; a contract already
    filled from a different screenshot is not offered again. Two truly
    identical contracts can both be filled from one pair of identical
    screenshots. When a draft still fits several contracts, those Plan
    cards are marked "Could be this one" with "Use for this contract".
  - **Offer screenshots.** A screenshot of the offer, taken before
    accepting, now counts: it fits only the first contract accepted
    within 2 minutes after it (5 s slack for the file time, inferred).
  - **Picture of the contract.** At a fill, the contract panel is cut
    out of the screenshot using where the reader found the words OFFERS,
    ABANDON and TRACK/UNTRACK, scaled to at most 1600 px wide and kept
    as `cargo/shots/<contract>.jpg` in the data folder (never the repo).
    When unsure where the panel is, no picture is kept rather than one
    with chat or server names in it. A picture of a contract no longer
    on the board is deleted when the app opens. Board version 7.
  - **Not built (Neo's call later).** Copying pictures to a folder Neo
    chooses (offered; moving his originals was advised against, the
    folder belongs to his capture app), watching the folder, a general
    Contracts tab.
  - Proof: `cargo test -p gc-cargo`: 87 unit and 32 screen tests pass,
    clippy and fmt clean (verified on Neo's PC). The cut-out on the word
    positions of a real 5120x1440 screenshot gives the panel found by
    hand (tested). Not verified: the Windows word boxes on a real
    screenshot, the offer screen's layout (a guess: if wrong, no
    picture), 2560x1440 screens, and how the new cards look on screen.

- **2026-12-17 Cargo: contract details from screenshots, first slice
  (H5).** Neo's yes after a trial on his own screenshot folder, with his
  conditions: no duplicated contracts, no way to add a contract from a
  screenshot in the first version, and the folder chosen in the app.
  - **Why.** The game writes amounts and place names to its log only for
    some contracts. Seen on Neo's logs of 16 and 17 December (two
    sessions, so likely, not proven): it writes them when no contract is
    tracked at the moment of accepting. The contract screen always shows
    them.
  - **Reader.** The text reader built into Windows (`Windows.Media.Ocr`,
    through the `windows` crate the capture code already uses). Nothing
    to download, nothing leaves the PC. Windows only; on other systems
    the button is there and off. Trial on Neo's folder (383 screenshots,
    5120x1440): none failed, about 0.4 s each, 24 contract screens
    picked out, 49 stops read. Today's three were checked against the
    screens and match; the 21 from June were not checked.
  - **No duplicates, by design.** A screenshot never adds a contract:
    the log decides which contracts exist. Screenshots of one contract
    (same pickup, and the same cargo, total amount and place at every
    stop) are one draft. A draft is matched to an open contract by stop
    count, pickup, cargo, the names and amounts the log has, and the
    time (not taken before the accept). One fit: "Fill in". Several
    equal fits: the player picks. No fit: left off the board and counted
    in the message. Offers (no Abandon button) are passed over.
  - **What a fill does.** Amounts the log lacks, marked "from
    screenshot" (an amount from the log replaces them, as with typed
    ones); place names into the learned table as "name from your
    contract screenshot" (a delivery line replaces them; a name typed by
    the player stays). A stop that cannot be told apart yet is kept with
    the contract and shown on its Plan card; naming the stop by hand, or
    a later log line, places it. Undo takes a fill back.
  - **Read once.** `cargo/shots.json` in the data folder lists the
    screenshots dealt with (file name, size and time only). Only
    screenshots taken since the oldest open contract are read, 80 at
    most per press.
  - **Privacy.** A screenshot shows more than the contract (server,
    chat, other players' names). Only the objectives are kept. The
    folder path is a preference in the app's data, not in the repo.
  - **Left out on purpose.** Adding a contract from a screenshot (Neo:
    "leave it out for the first one"), payouts, the contract id the
    debug overlay shows, watching the folder, other systems.
  - Proof: 5 new unit tests and 3 new screen tests (a stand-in reader,
    so they run on Linux too). `cargo test -p gc-cargo`: 72 unit and 23
    screen tests pass, clippy and fmt clean (verified on Neo's PC). The
    real reader, run from the Rust code on his folder against the test
    app's saved board (read-only): two contracts found on three
    screenshots, each fitting exactly one open contract; the one the log
    had no amounts for would gain three amounts and one place name
    (verified). Not verified: the button in the running app.

- **2026-12-17 Cargo: name a place by hand, typed-in SCU in the Fly view,
  and a tracking fix (H8, H9).** Neo chose "small fixes first".
  - **Name a place by hand (H8).** In By location, a place the log has
    not named has "Name this place" (then "Rename"). The name is kept in
    `cargo/places.json` with the learned ones, marked "named by you", and
    is used for every contract that stops at that position, in all three
    views. Undo takes it back; saving an empty name returns the place to
    its "Unnamed stop" letter. A name from a delivery line replaces a hand
    name (it keeps the player's spelling when they agree), and a place a
    delivery line has named cannot be renamed. A contract title never
    changes a hand name.
  - **Typed-in SCU counts in the route (H9).** A stop with a typed
    amount is now a leg of the suggested route and a stop in the Fly view,
    under its learned name, hand name or "Unnamed stop" label, marked
    "(typed in)". It counts in "SCU to move" (the tile says "part typed
    in"), in the hold bar and in the "more than your hold" note. "Mark
    delivered here" works on such a stop. Still true: the hold bar counts
    every amount on the route whether or not it is picked up yet
    (inferred, as before).
  - **Fix: "tracked in game" for stops with no amount.** The board only
    marked the tracked stop when the log gave it an amount, so the stops
    with no delivery lines, the ones that most need telling apart, never
    showed it. The 2026-12-16 report said they would; that was wrong. Now
    any stop not yet done is marked, in By location and on the Fly card.
  - Proof: 3 new unit tests and 2 new screen tests; the tracking test
    failed before the fix. `cargo test -p gc-cargo`: 67 unit and 20
    screen tests pass, clippy and fmt clean (verified on Neo's PC). Not
    verified: the screen in a real session.

- **2026-12-16 Cargo board by location, and typed-in SCU (H2 and H4).**
  Neo's words: "flip the board view to destination so I know how much I
  need to drop off/pickup by location." Built in `gc-cargo`; `gc-parse` is
  untouched (the new details are read from the raw line).
  - **A third view, "By location"**, beside Fly and Plan, remembered like
    them (`cargo.view` = `places`). Each place lists what to pick up and
    what to drop off there: contract, cargo, SCU where known, "To do" or
    "Done", with SCU totals per place and for the whole board. Only open
    contracts are shown; places with nothing left sink to the bottom.
  - **A place is its marker position**, in whole metres, read from
    `position [x:, y:, z:]` on the marker line; two positions within 2 m
    on every axis are one place. `zoneHostId` is not read (it changes per
    session, H3 check). Each stop keeps its position on the board
    (format 5).
  - **Names are learned on the player's own PC** and saved in the app's
    data folder as `cargo/places.json` (positions and place names only;
    never in the repo, never sent anywhere). Two rules: a "Deliver ... to
    Place" line names the position of the marker with the same mission
    and drop-off id (verified join, same ids on both lines); a contract
    title "from Place" or "to Place" names that side's position when the
    contract has exactly one position on that side (inferred, shown as
    "name from a contract title (inferred)"). A delivery-line name
    replaces a title name; the first delivery-line name stays. "Stanton
    System" and "Pyro System" are never learned. Ids are joined inside one
    game launch only.
  - Names are learned from every log the board reads, old ones included,
    so **Full resync fills the table from the whole log history**; the
    normal Resync learns from the files it reads.
  - **A place the log never named shows as "Unnamed stop A"** (B, C, ...).
    The letter is saved with the position, so the same place has the same
    label next week. A stop with neither position nor name (a board saved
    before this, until a Resync re-reads its markers) is under "Place not
    in the log".
  - **No distances and no visit order**: positions are local to their
    zone, so the view lists places and never measures between them. The
    route search (H6) still needs another source for that.
  - **Typed-in SCU**: on a drop-off stop whose amount is not in the log
    (By location rows and Plan cards), "Type in SCU" opens a small field.
    The amount is saved on the stop apart from the log's (`scuTyped`),
    shown as "typed in", counted in the place totals with the typed part
    called out, and can be undone. A delivery line's amount replaces it,
    and typing is then refused for that stop. A typed amount never counts
    as progress and never finishes a contract.
  - Limits, stated plainly: for a contract with no delivery lines the
    board still cannot say *which* unnamed stop is which station; the
    contract screen can. A stop the game tracks shows "tracked in game",
    which is one way to tell them apart. The Fly view and the suggested
    route do not use typed amounts yet. Pickup rows show the contract's
    whole amount: the log does not split cargo between several pickups.
  - The same place can be written long or short ("Checkmate" and
    "Checkmate at the L4 Lagrange of Pyro II"); the short form is kept.
    The game sometimes writes a placeholder ("Destinationname") where a
    name should be; that is never learned.
  - Proof: 8 new unit tests and 4 new screen tests; `cargo test -p
    gc-cargo` passes 64 unit and 18 screen tests, clippy and fmt are clean
    (verified, on Neo's PC; the Windows app build is left to CI). The
    naming rules were also run read-only over Neo's logs with
    `check_logs` (651 files, 20.4 million lines; nothing from them is in
    the repo): 265 joins by a delivery line and 240 by a title named 51
    positions; no name ended up on two positions; five positions were
    offered two names, four of them the long and short form of one place
    and one the placeholder above (verified by that run).
  - Not verified: the screen with a real session (headless screen tests
    only), and how the labels read in play.


- **2026-12-16 Cargo Resync reads only the logs that can matter (H1).**
  Neo asked for a quick Resync beside the full one. Built as he agreed:
  - "Resync" reads today's log, then only saved logs whose file date is
    after the oldest open contract's accept, less two days. A Resync only
    updates contracts on the board, and a contract cannot be in a log
    written before it was accepted. No open contract: today's log only.
    An open contract with no readable time: every file.
  - "Full resync" (More menu) reads every file, as before.
  - In gc-core this is `LineObserver::replay_since_ms` (default: every
    file); only the cargo board uses it.
  - Why two days: the file date of a saved log is usually its last line's
    time (median gap 0 s over 648 files) but was earlier in 8 files, by
    0.5 to 14.8 hours (measured on Neo's PC; cause not known).
  - Not a fixed "last 10 minutes": the game writes one file per launch,
    and his contracts that day were an hour old when the board was wrong.
- **2026-12-16 Marker positions identify a place (H3 check, read-only).**
  Over 649 of Neo's logs: 1,569 hauling marker lines in 70 files, 473 of
  them tied to a place name by a delivery line or a "from X" / "to X"
  title (49 names). Verified:
  - Every real place name had exactly one position (to 1 m) across all
    sessions. No two real places shared a position; the closest two were
    9.5 km apart (August Dunlow Spaceport and Orison).
  - `zoneHostId` is not stable: one place appeared under up to 18 ids. It
    changes between sessions. Do not key on it.
  - The generic names "Stanton System" and "Pyro System" each covered
    several positions, and 12 of those positions matched a real place
    seen elsewhere (for example Seraphim Station, Checkmate, Starlight
    Service Station). So a learned position table also fixes the generic
    names. "Ruin Station" and "Ruin Station above Pyro VI" are one place.
  - Limit: positions are measured from the marker's own zone (a planet or
    a station's surroundings), not from one origin: Ruin Station reads 448
    km from its origin, Stanton Gateway 43 km. So the numbers give place
    identity, and distance only between places of one zone. Distances
    between zones need another source (inferred from the magnitudes).
  - So H2 (board by location) can key places on position and learn names
    locally; H6 (route search) still needs a distance table or a rule
    such as "same zone first".

- **2026-12-16 Cargo Resync reads today's log first and shows progress.**
  Neo's Resync took about three minutes to fix a board that only needed
  today's log, because a replay read all 1,649 old files first. Now:
  - A module can ask a replay for the live log first
    (`LineObserver::replay_live_first`, default off). Only the cargo board
    asks. Other modules keep archive first, then live.
  - A replay tells its module how many files are read
    (`on_replay_progress`). The Cargo tab shows "reading today's log
    first", then "Older logs: n of m files" with a bar.
  - Why the order is safe for the board: in a replay every line only
    updates contracts already on the board, and progress only moves
    forward. A test replays the same two files in both orders: open
    contracts come out identical, and every contract ends the same way.
    One difference is by design and not shown anywhere: a finished
    contract ignores lines read after its end line, so detail from an older
    file may be missing on it.
  - Not measured on Neo's machine yet: how fast the board is right after
    pressing Resync (expected: seconds).

- **2026-12-16 Cargo board: every contract shows its cargo, stops and
  pickups, from marker lines.** Neo ran the build against a live session
  with six Red Wind contracts and sent the game's contract screens: the
  board had amounts and places for one contract only, and two contracts he
  had loaded sat under "Accepted". What his live log showed (verified by
  reading it; nothing from it is in the repo):
  - The game wrote "Deliver x/y SCU" lines for the first contract accepted
    and for none of the other five. Why is not known (inferred: only for
    the contract the game tracks). So amounts and drop-off places are in
    the log for some contracts only.
  - Every contract got marker lines at accept
    (`CLocalMissionPhaseMarker::CreateMarker`) naming its contract (for
    example `..._RuinToStation_Waste_CargoHauling_SingleToMulti2`) and one
    line per pickup and drop-off objective. The board now reads these from
    the raw line: the cargo is the word before `CargoHauling` in the
    contract name (inferred from the name; other name shapes give none),
    and each drop-off objective becomes a stop with no amount or place.
    Ten stops for the six contracts, matching the game's screens.
  - With the stops listed by markers, a contract with no delivery lines
    still completes stop by stop from the objective-state line, and is done
    when every listed stop is.
  - Pickups: the objective-state line reported all seven Ruin Station
    pickups as completed. "Carrying" now means a pickup objective is
    completed; before it meant "has delivery lines", which is true from
    accept. A contract with delivery lines and no pickup is "Accepted".
    The pickup count is the objectives seen (markers and state lines); a
    one-pickup, two-drop contract has two pickup objectives but only one
    pickup marker, so the total can grow from 1 to 2 as they complete.
  - Cards show cargo, "Picked up n of m", "n of m stops delivered", and say
    when amounts and places are not in the log. The old note "The cargo
    shows once you pick it up in game" was wrong and is replaced.
  - Board format 4; older files load. A board saved before this fills in
    from Resync, which re-reads the markers for contracts already on it.
  - Still not in the log for those contracts: SCU amounts, pickup and
    drop-off place names. The marker lines carry a position; no licensed
    place table exists to turn it into a station. The contract screen has
    all of it, which is what phase 3 (screenshot reading) is for.

- **2026-12-16 Cargo board checked against real logs; stops now complete
  from the game's objective-state line.** Neo gave read access to his game
  folder on SNOWFLAKE and said "Write the fixes". `check_logs` ran over
  650 log files (20.4 million lines, builds 4.5 to 4.10 and 1.0); nothing
  from them is in the repo. What the logs showed (verified by that run)
  and what changed:
  - "Contract Accepted": every line read (3,425). No change.
  - "Deliver x/y SCU": 32 lines from build 4.6 were missed because the
    drop-off id ends in two numbers (`dropoff_<guid>_0_0`). The pattern now
    takes one or more.
  - These delivery lines arrive when the contract is accepted and are not
    sent again as cargo is delivered: of 311 stops, none ever reached its
    full amount. So until now a contract could only close on the mission's
    end line, and "Partly delivered" never happened.
  - New rule: `<ObjectiveUpserted> ... mission_id <id> - objective_id
    dropoff_<guid>_<n> - state MISSION_OBJECTIVE_STATE_COMPLETED` marks
    that stop delivered (`Parcel::log_delivered`, shown as full). Seen on
    builds 4.6, 4.8 and 4.10: 522 completed stops. It is read from the raw
    line in `gc-cargo`, because upstream's `mission:objective:state` rule
    only takes plain-guid objective ids and `gc-parse` must match upstream.
    A completed stop stays completed; the game's "0/7" for it after a
    relaunch is no longer counted as out of order. It never adds a
    contract, and old logs and Resync apply it to known contracts.
  - The same line with state INPROGRESS marks the stop "tracked in game"
    and clears when that stop completes. This replaces reading the text of
    `UpdateActiveObjective` for hauling: every hauling objective carries
    the placeholder `<= UNINITIALIZED =>` there (1,049 of 1,063 drop-off
    lines), which the Fly view would have shown as the tracked objective.
    That placeholder is now ignored. Inferred: that INPROGRESS means the
    player is working that stop; the log does not say what triggers it.
  - "Dropoff created" (`CreateHaulingObjectiveHandler`): not in any of
    these logs. The rule is kept for logs that have it, unverified here.
    76 stops name only a system ("Nyx System"); 3 were named later by
    another delivery line. They show the system name.
  - The guid inside a drop-off id belongs to the contract type, not the
    mission: 24 of 68 were used by more than one mission, one by 23. Stops
    were already keyed by mission and drop-off id together; a test now
    holds that. The station table filled by "Dropoff created" is keyed by
    guid alone and would mix missions if that line ever appears; left as
    is, since the line carries no mission id.
  - Build 4.6 writes "Objective Complete: Deliver ..." over two lines, the
    ids on the second (66 notices). They were counted as unreadable cargo
    lines and would have raised the "a game update may have changed them"
    note; they are no longer counted. The stop's completion comes from the
    objective-state line.
  - Board format 3 (`logDelivered`, the tracked parcel); formats 1 and 2
    load.
  - Open, for Neo: the same line reports pickups (521 "pickup completed").
    The "Carrying" column today means "has delivery lines", which on real
    logs is true from the moment of accept; pickup completed could drive it
    properly. Not built.

- **2026-12-14 Cargo board: keeping it in step with the game.** Neo: "Ensure
  you bake in error and issue handling. There's nothing more annoying than
  the game and app losing sync or not updating when a part of the mission
  has been completed. Also check for active mission." Neo chose hand fixes
  with undo. This supersedes "Plan cards move only from the log" and "only
  the live `Game.log` feeds the board" below.
  - Old logs and a Resync (`Action::Replay("cargo")`) now feed the board,
    but only update contracts already on it: an end line closes one, a
    delivery line moves it forward. They never add a contract or start a
    session. A session played while the app was closed therefore still
    closes its contracts.
  - Progress only moves forward per drop-off; an older "0/7" after "4/7"
    is ignored and counted. After the log's end line, later lines never
    reopen a contract.
  - Active missions: a mission marker line whose generator is hauling adds
    the contract as "active, details not in the log yet" (app started
    mid-run). Start, marker and objective lines naming a contract keep it
    fresh (it stops being "carried over"). The game's tracked objective
    (`UpdateActiveObjective`) marks its stop "tracked in game" and leads
    the Fly view when no live position is known; it never changes progress
    (the line has no mission id).
  - Hand fixes: Mark delivered (one stop, or all of a contract), Mark done,
    Mark abandoned, Remove, each labelled "set by you" and undoable (last
    20, this run only). The log's end line beats a hand mark; a hand mark
    beats log progress; a removed contract never comes back from log lines
    until restored.
  - Health: a banner when contracts are open and no live line came for 10
    minutes; cards with no line for 30 minutes (log time) say "check in
    game"; counts of unreadable cargo-looking lines warn of a game format
    change (counts only, no text kept).
  - Storage: an unreadable `board.json` is kept as `board.json.bad`; a
    failed save keeps the board in memory, says so, and clears once a save
    works. Board format 2; format 1 files load.
  - Inferred, not verified: the marker, start, objective-state and tracked
    objective shapes come from upstream's parser rules; none was checked
    against a real hauling log in this repo.

- **2026-12-14 Cargo board (phase 1 of the cargo route planner).** Neo chose
  three phases, screenshot reading on the PC only, no cloud. Choices in
  phase 1, each reversible:
  - The hauling lines are read from the raw line inside `gc-cargo`, not
    added to `gc-parse`: `gc-parse` must give exactly upstream's output
    (golden tests), where these lines are `mission:notification`.
  - Only the live `Game.log` feeds the board; old logs and replays are past
    launches, not hauls in hand. Sessions are keyed by the `Log started`
    time so reading a log twice adds nothing.
  - Saved as a small JSON file (`cargo/board.json`), written after each
    change; the board is tens of contracts, not a history.
  - The fork's UEX snapshot (`data/uex-reference.json`) is not ported: no
    redistribution grant was found. Planets come from name and token rules.
  - The hauling-title filter is wider than the fork's (`haul` anywhere, so
    "Linehaul" counts; also "courier").
  - Two views (Neo, 2026-12-14): Fly (next stop, hold, route) and Plan
    (status columns). Plan cards move only from the log, never by hand,
    so the board cannot disagree with the game. A position slot
    (`set_position`, place names only) waits for 5.0 telemetry (T8); with
    no feed the Fly view advances on log progress alone.

- **2026-12-12 Quiet servers tab uses `jiff` for time zones.** The tab needs
  every region's local hour and weekday on a chosen day, with daylight
  saving, for any city or time zone the player picks. `jiff` 1.1 (MIT or
  Unlicense) with its bundled time-zone database (`tzdb-bundle-always`)
  gives the same answer on Windows, Linux and macOS without reading the
  system's zone files; the system zone is only used to pick the default.
  Cost: about 0.2 MiB of zone data in the app (the bundled data file is
  204 KiB, verified; the installer size change was not measured). Alternative was `chrono-tz`; not
  taken because `jiff` handles the daylight-saving gaps directly.
  Reversible: the zone code sits behind five small helpers in
  `gc-insights/src/quiet/mod.rs`.

- **2026-12-03 Sync to upstream `feature/passport`** (Neo: "yes bring in
  passport sync from feature/passport"). Merged into `rust-rebuild` after
  the full gate passed on macOS (581 Rust tests, 13 sidecar tests, lint,
  format, patch check, app self-check; verified). Choices made in the port,
  each reversible:
  - `fabric-login/open` and `/resolve` removed from the sidecar: upstream
    retired `fabric://login`; websites reach the identity through linked
    signers (`delegation` routes), now a Rust screen.
  - gc-server refuses delegation writes from its web port (they act as the
    unlocked identity); the Rust UI reaches the sidecar directly. The web
    dashboard therefore cannot approve linked-signer requests.
  - Group withdrawals follow upstream: the typed form is the only
    confirmation (the old Rust confirm step is gone); nothing is broadcast
    until k signers sign.
  - The root `README.md` is fork-owned (sync keeps ours) and describes the
    Rust app.
  - `golden/gen.js` refuses to run where `/tmp` is a symlink (macOS).

- **2026-12-02 How upstream features flow in** (Neo: "This will need to
  consume features from upstream from the master branch. We must ensure
  that's possible even if it requires rework before it can work with the
  rust build.")
  - By tree sync, not by merge. `rust/tools/upstream-sync/sync.py sync <ref>`
    builds a local branch whose non-Rust files are exactly the upstream ref's
    tree, re-applies the fork's JS sidecar delta from a patch series
    (`rust/tools/upstream-sync/patches/`, one patch per file), keeps `rust/`
    and the fork's workflows, and records the upstream commit in
    `rust/UPSTREAM.md` so the next sync diffs from it. This works without
    shared git history (verified against `master`, which has none with our
    base). Nothing is pushed or merged by the tool; a sync branch is merged
    into `rust-rebuild` only after the gate passes and Neo agrees.
  - What is carried automatically: everything the Node sidecar runs
    (Fabric, Passport, catalogs, groups, wallet, chat: the JS under
    `functions/`, `services/`, `types/` and the rest) and the web assets
    gc-server serves as is. What needs Rust work: changes to the log parser,
    history store, log discovery, the log routes gc-server answers itself,
    Electron shell behaviour, and the native screens. The report sorts every
    changed file with `port-map.json`, compares the new JS parser with the
    Rust parser line by line on the golden fixtures, lists added and removed
    routes and the Rust screens that call a removed one, and runs the sidecar
    Node test and `cargo test --workspace` on the synced tree.
  - The fork's own JS stays inside the patch series. After changing it, run
    `sync.py export-patches`; the `upstream-drift` workflow fails when the
    series is stale.
  - `upstream-drift` (`.github/workflows/upstream-drift.yml`, weekly and on
    demand) runs the report against upstream `master`, read-only, and keeps
    it as a workflow artifact. Its own workflow file, so the schedule does
    not start the build, installer and performance jobs.
  - **Today `master` is older than our base** (master be749d8, 2026-08-12;
    base `feature/rsi` b9c88e6, 2026-10-13; verified). Syncing to it would
    remove features, not add them (519 files deleted, 70 routes gone, 3 of 5
    patches conflict). The path is in place and the weekly report will show
    when `master` moves past our base. The newest upstream work is on
    `feature/passport`; what syncing to it costs is in
    `rust/docs/upstream/feature-passport.md` (parser unchanged; sidecar
    patch, identity and group-wallet screens, Node 26 and a lock file that
    `npm ci` rejects).
  - Open for Neo: sync to `feature/passport` now, or wait until upstream
    merges it into `master`? (Eric may be the one to ask about merging.)
- **2026-12-02 Passport and the Fabric screens ship in v1** (Neo: "as long
  as we can continue to leverage fabric from the master branch then yes go
  ahead"). They run through the Node sidecar, so they move into Wave 2.
- **2026-12-02 Fabric is used, never forked.** The sidecar loads FabricLabs'
  own `@fabric/core`, `@fabric/http`, `@fabric/hub` and `@fabric/discord`
  packages; nothing in Rust reimplements or patches them. Which Fabric branch
  it uses is one line (the dependency pin), so it follows whatever the app
  uses and can track Fabric `master`. Today `feature/rsi` pins Fabric's
  `feature/rsi` branches, which are ahead of Fabric `master` (core by 139
  commits on 2026-12-02); when Eric merges them, the sidecar follows.
- **2026-12-02 JS changes in the fork are allowed, app code only.** Neo
  approved a small change to the fork's JS so Fabric can run as a sidecar
  (local mode, an ingest route, clean shutdown). It touches GoonCitizen's own
  files, never the `@fabric/*` packages, and stays in Neo's fork.
- **2026-12-02 Base branch.** `rust-rebuild` branches from upstream
  `feature/rsi` at b9c88e6 ("Fix proposal signing"), the base of Neo's other
  feature branches. `feature/passport` (dfbe14d) is newer and has the
  Passport work; specs note where it differs. Rebase later if Neo wants.
- **2026-12-02 Architecture.** Rust core and egui UI (option D in the
  proposal); Fabric and Passport stay in JS, in a Node sidecar.
- **2026-12-02 Golden files.** Generated by `golden/gen.js` with TZ pinned to
  UTC and a fixed ingest path, because heat buckets use local time and
  session ids hash the file path. Fixture handles and ids replaced with
  placeholders.
- **2026-12-02 Event shape.** `ParsedLine` keeps the common fields typed and
  every kind-specific field verbatim, so the port is checked against the JS
  output byte for byte. Typed accessors come in Wave 1.
- **2026-12-02 Ids.** Record ids stay bit-exact with the JS `idFor` (sha256,
  first 32 hex chars). Verified for every record type in the golden files.

- **2026-12-02 Wave 2 split and v1 routing.** The Rust server answers the
  game-log routes (server.md 2.1-2.2, plus snapshots) from the new gc-core
  engine through the `LocalApi` trait in gc-model. Every other route
  (settings, catalogs, fleets, RSI, Fabric, Passport) is passed through to
  the Node sidecar in v1, because those are not what makes the app lag; they
  can move into Rust later one by one. Wave 2a builds gc-core, gc-server,
  gc-bridge with the sidecar JS change, and gc-overlay with gc-capture;
  Wave 2b builds the app screens on top.
- **2026-12-02 Passport flavour follows the base branch.** On `feature/rsi`
  the sidecar provides the `fabric://` sign-in; moving the base to
  `feature/passport` brings Passport v2 with it, since the sidecar is the JS.

## Wave 1 notes (2026-12-02)

- gc-parse ports the 55 base rules; only `mission:notification` needs
  `fancy-regex` (lookahead). Owner-feature parsers (death report, ledger,
  shard capture, mining) are a follow-up.
- gc-tail checks fixed drives only on Windows and never walks whole drives;
  the live tail keeps a 700 ms metadata-only check behind file-system events.
- gc-store writes rows, heat, counters and the file cursor in one SQLite
  transaction; a batch must start at the stored cursor. rusqlite is pinned to
  0.37 (it once kept Rust 1.85 support; the workspace now needs 1.95, see
  Wave 2b notes).
- gc-ui-kit bundles Inter, Archivo and Geist Mono (SIL Open Font License) and
  credits ArtCraft (MIT or Apache-2.0). Screenshot snapshots need a GPU and
  are behind the `snapshots` feature; generate them on a PC with
  `UPDATE_SNAPSHOTS=1 cargo test -p gc-ui-kit --features snapshots`.

## Wave 2a notes (2026-12-02)

- gc-core runs the engine: live tail, one store worker, archive backfill and
  the `LocalApi` routes. It keeps `corpus.json` and `live-log.json` in the
  data folder. A rotated live log is matched to the live file's identity and
  not counted again (open item 9). The activity-tree root uses the JS
  fallback hash, not the Fabric tree root.
- gc-server binds `127.0.0.1:3041` (then +1, +2, then any free port), refuses
  non-loopback binds unless asked, and proxies non-log routes to the sidecar.
- Sidecar token header: `X-Sidecar-Token` on both sides (gc-server was
  aligned at merge). gc-server strips any copy a client sends, and drops
  `Origin`, before forwarding.
- Snapshot index: `index.json`, an array of `{id, ts, file, bytes, width,
  height}`, `ts` ISO 8601 UTC. gc-capture writes it, gc-server reads it.
- gc-bridge supervises the JS sidecar (`SC_MODE=sidecar`, loopback only,
  per-launch token, low priority, restart with backoff). Its history is in
  memory only, so the sidecar's game summary covers the current run.
- gc-capture's DXGI (DirectX Graphics Infrastructure) capture is type-checked
  for Windows but has not run on a real PC yet. It captures output 0 of
  adapter 0, full screen only.
- The sidecar's lower priority (nice 10) is verified on Linux CI only; macOS
  CI reported 0 and is not explained yet. Windows uses below-normal priority
  (not yet checked on a real PC).
- Overlay opacity still uses the kit's `OVERLAY_BG` (open item 10).

## Wave 2b contract (2026-12-02)

- New crate `gc-screen` (orchestrator-owned): the `Screen` trait, `Cx`
  (LocalApi in process, `Remote` for sidecar routes on worker threads,
  `Gates`, `Prefs`, `Action` outbox), `Registry`, `Poller`, and test fakes
  behind the `testing` feature.
- Screens poll the sidecar only while shown (`Poller` ticks from `show`), so
  hidden tabs cost nothing. Game-log screens read gc-core in process and
  refresh on `HistoryUpdated`, not on a timer.
- Screens crates: `gc-screens-local` (Home and analysis, feed, logs,
  library), `gc-screens-identity` (Passport, identity, wallet, peers,
  notifications), `gc-screens-social` (chat, groups, contracts board).
  `gc-app` is the shell and wires every crate. Map, fleets, files and
  profiles follow in Wave 2c.


1. (Decided 2026-12-02: yes, see above.)
2. **Measure SNOWFLAKE first?** Run `tools/measure-electron.ps1` on Neo's PC
   before Wave 1 so there is a baseline to beat. Optional but recommended.
3. (Decided 2026-12-02: patch the fork's app JS for a local sidecar mode,
   in Wave 2 with gc-bridge.)
4. **Run beside Electron, or replace it?** During Waves 1 and 2 the Rust app
   can run next to the Electron app (read-only on the same logs) for
   comparison. Replacing comes at Wave 3.
5. **Wallet and documents in v1?** They depend on the sidecar mode above.
6. **Who holds the signing key** for the sidecar's Fabric identity, and should
   the sidecar accept inbound Fabric connections or only dial out?
8. **Heat across daylight saving.** The JS buckets heat in local time line by
   line; gc-store uses one offset per batch, so old archives that cross a
   clock change differ slightly. Recommendation: switch heat to UTC on
   purpose and convert when drawing.
9. **Rotated live log counted twice.** When `Game.log` rotates into
   `logbackups`, the JS counts its heat and session again. Fix in Wave 2 by
   matching the backup to the live file's identity before ingesting.
10. **Status colours and overlay opacity** chosen by the design-kit agent
   (friendly teal, crimestat orange-red, overlay about 45% opaque versus 22%
   today) need Neo's eye on a screenshot.
11. **Lagging subscribers.** `BusMessage` has no `Lagged` variant; gc-core
   resends the latest `LogStatus` and `HistoryUpdated` instead. Add a proper
   variant only if a screen needs it.
12. **Signing in the UI.** (Done in Wave 2c, needs Neo's nod on the shape.)
   No `Action::SignMessage`: the contract screen calls a new sidecar route
   itself, `POST P/identity/sign {kind:'mission.accept', claimId}`, then
   sends the signature to `P/claims/:id/validate`. The sidecar builds the
   message from its own register (`MissionManager.acceptanceMessage`, the
   bytes Electron's `identity:sign-message` signs), so it is not a general
   signing oracle; it refuses while locked, for a claim that is not pending,
   and for an identity that is not one of the contract's authorities.
   gc-server no longer forwards the sidecar-only routes (sign, derive,
   session, ingest, shutdown, fabric-login) from its web port, and refuses
   paths the sidecar's URL parser would rewrite. Verified: Node test (the
   register accepts the signature end to end), gc-screens-social and
   gc-server tests. Open (inferred from the JS, not tested): for k > 1
   authorities, `validateClaim` wants all k signatures in one request and
   nothing collects them across signers, so k > 1 cannot complete from this
   app, nor from Electron's UI, which also sends one signature.
13. **macOS CI flake.** `gc-core` test `shutdown_is_clean_and_quick` timed
   out once on macOS ("finish after restart"); not reproduced on Linux in 85
   runs. Wave 2c: cause not found; Wave 2d: the suspected cause is fixed
   (below), so the item stays open only until macOS CI passes again. What
   was checked:
   - Read (not proven on macOS): every restart path in `worker.rs`
     `sync_live` and `gc-store` `ingest` converges. A stop mid-file leaves
     a cursor with `size == offset` and `mtime -1`, so the next run resumes;
     a stop at exactly the last line still writes the session on the next
     run's empty end-of-file batch; a false rotation re-reads from 0 but rows
     and sessions are keyed, so nothing is counted twice. The store is
     transactional per batch, cursor included.
   - Swept on Linux (verified, not committed): stop after 0 to 58.5 ms in
     1.5 ms steps, batch sizes 1, 5 and 50 (120 restarts): all converged.
   - One real gap, found by reading: the store caught up with the live
     log only at start and on new lines. If that one catch-up ended early
     (an ingest error such as a database busy past the 5 s timeout, a read
     error, or `stat` failing), nothing retried until the game wrote again,
     so history stayed behind. That would look exactly like this timeout.
     **Wave 2d: fixed in gc-core** (`worker.rs`): an early-ended live
     catch-up is retried on a timer, 250 ms doubling to 30 s, at most 8
     times, then the worker records "still failing … waiting for new lines"
     in `historySync.error`; new lines start a new round. Once caught up no
     timer is armed (the idle worker blocks on its channel). Verified by
     `gc-core` test `early_ended_live_catch_up_is_retried` (failures
     injected through a test hook, `Tuning::live_probe`; the test fails with
     the retry disabled). Still inferred: that this was the macOS cause; the
     test has not been rerun on macOS CI yet. Not covered: a failure while
     settling a rotated log (`finish_rotated`) is not retried.
   - macOS-only differences in play: FSEvents for the tail watcher
     (`notify`), `/var` -> `/private/var` temp paths (keys are canonical, so
     inferred harmless), APFS `fs::copy` clones.
   The test is not skipped and its 20 s bound is unchanged (625 lines need
   well under a second). On timeout it now reports the published counts,
   the counts read straight from the database, `historySync` (with its last
   error) and the live file's cursor, so the next failure says whether the
   store fell behind or only the published counts did.
14. **Library "Delete all"** (Done in Wave 2c.) The screen pushes
   `Action::DeleteSnapshots`; the shell deletes through the running
   snapshotter's store, and the grid re-reads until it is empty. Verified
   by the gc-screens-local Library test (the shell's part is played by the
   test).

15. **Release signing key and where releases are published** (needs Neo's
   yes; nothing is published until then). The updater (`gc-update`) only
   installs an MSI signed with the Ed25519 key compiled into the app, and the
   key in the code is a placeholder, so today every update is refused (fail
   closed, tested). Two decisions: (a) who holds the private key and where it
   lives (Neo's own machine, an offline drive, or a CI secret; a CI secret
   means anyone who can change the workflow can sign); (b) whether to publish
   releases (the MSI plus its `.sig`) on the fork's GitHub Releases, which is
   the default feed (`Neorion/star-citizen-live`, `releases/latest`). Once
   decided: `rust/tools/sign-release keygen`, paste the printed public key
   over `RELEASE_PUBLIC_KEY` in `gc-update/src/lib.rs`, flip the test
   `shipped_key_is_still_the_placeholder`.

7. **@fabric packages.** The pinned git commits must stay fetchable for the
   sidecar build; confirm with Eric.

## Wave 3 installer notes (2026-12-02)

- **Tool: WiX Toolset v5.0.2**, installed in CI with
  `dotnet tool install --global wix --version 5.0.2` (the .NET SDK is on
  `windows-latest`; no MSI or Chocolatey step). Why: per-user MSIs need
  hand-written components (HKCU key paths, RemoveFolder) that cargo-wix's
  template does not give, and cargo-wix drives WiX v3 (candle and light),
  which is no longer on the newest runner images (inferred from the
  cargo-wix docs as remembered, not re-checked). v5 over v6/v7: v5 is under the MS-RL
  licence alone; v7 needs an explicit acceptance of the Open Source
  Maintenance Fee EULA in CI (FireGiant's v7 notes; for v6, inferred, not
  read). v5 is out of community support, so moving to v6+ is a later
  call for Neo. Source: `rust/tools/installer/gc-app.wxs`.
- **Package:** `Scope="perUser"` (no elevation; summary word count bit 8),
  installs to `%LOCALAPPDATA%\Programs\GoonCitizen-rs`, one Start menu
  shortcut, no Run key or Startup shortcut. UpgradeCode
  `FB3D6B1D-B674-4789-9AD0-81273C73639D` is fixed for good: every later
  MSI removes the older one first (major upgrade scheduled
  `afterInstallValidate`, same-version rebuilds included), so Apps keeps
  one entry. Version: gc-app's Cargo version, which must stay plain
  `x.y.z` (bundle.py refuses pre-release versions). Unsigned.
- **Uninstall keeps the data folder** (`%APPDATA%\GoonCitizen-rs`): the
  package never contains it. There is no "also delete my data" box: an MSI
  removed from Settings > Apps shows no dialog. Neo may want one later
  (a small uninstall-only custom action or a button in the app).
- **Layout next to the exe:** `node\node.exe` (+ LICENSE) and `app\`
  (the JS tree and its `node_modules`). gc-bridge looks for
  `<exe dir>\node\node.exe` after `GC_SIDECAR_NODE` and before `PATH`,
  and `locate_app_dir` accepts an ancestor's `app` folder; gc-screens-places
  finds `app\assets\map` the same way. Unit-tested on Linux.
- **Node runtime:** official `node-v24.15.0-win-x64.zip` (the exact
  `engines` version), checked against a sha256 pinned in `bundle.py` and
  against the release's SHASUMS256.txt (verified, including a tampered
  zip and a mismatching list being refused). Only `node.exe` and LICENSE
  are kept.
- **App files:** taken from `git ls-files` for package.json and its lock,
  LICENSE, constants.js, `settings/local.js` and `example.js` (not
  `auth.txt`), and the folders scripts, services, functions, types,
  components, contracts, data, assets. Chosen by tracing the sidecar's
  requires and file reads over its routes plus a static scan of relative
  requires (only an unused browser component points outside).
- **node_modules:** `npm ci --omit=dev --allow-git=all` against the
  committed lock, nothing deleted afterwards, @fabric packages untouched;
  bundle.py checks each @fabric package is installed at the commit the
  lock pins, and fails with a pointer to open item 7 if the git pins
  cannot be fetched. Measured on Linux (same lock): 1,042 packages,
  about 43,300 files in 4,500 folders, 930 MB, longest path 157 characters
  (limit checked: 185). Size, inferred from gzip: an MSI around 250 MB.
- **`gc-app --version` / `--self-check`:** print and exit, no window. The
  self-check finds Node and the app folder, the four @fabric packages, the
  web assets and map manifest, then starts the sidecar with Fabric off in
  a temporary folder, reads its health and stops it. Verified on Linux
  from an assembled bundle (bundled Node found with no node on `PATH`;
  sidecar healthy, stopped, nothing left running, nothing written into
  the app folder) and a failing run with node_modules removed.
- **CI job `windows-msi`:** builds the exe, the bundle and the MSI, plus a
  tiny 0.0.1 MSI with the same UpgradeCode; installs both silently in that
  order, checks the upgrade, files (installed set equals staged set),
  shortcut, HKCU-only registration, no login entry, runs `--version` and
  `--self-check` from the install, uninstalls and checks removal and that
  the data folder stays. ICE validation runs but does not fail the job.
  Uploads the MSI as an artifact (14 days). Not run yet: written only;
  everything Windows-specific in it is inferred until the first run.
- **Open for the lead/Neo:**
  - `@choreruiz/capacitor-node-js` (Android only, 362 MB, about 100 MB of
    the MSI) is a production dependency in package.json, so npm installs it
    and the MSI ships it. The Electron build excluded it. Moving it to
    `optionalDependencies` or dropping it from the desktop bundle needs a
    decision.
    Resolved 2026-12-02: bundle.py drops it from the desktop bundle after
    `npm ci`, matching the Electron build; package.json (upstream's) is
    unchanged.
  - Node 24.15.0 matches `engines` but is not the newest 24.x
    (24.22.3 was a security release, 24.23.0 is current); bumping is a
    two-line change in bundle.py once Fabric's engines allow it.
  - Code signing (later, with Neo's decision).

## Wave 2d notes (2026-12-02)

- **Merged:** gc-screens-fleets (Fleets tab, `ShipPicker`, `/profiles/<pk>`),
  gc-screens-files (Files tab, `/files/<id>`, `/collections/<kind>/<id>`,
  header search), and the server branch (deaths, shards, ledger and mining
  routes; live catch-up retry in gc-core; local times on the insights
  screens). 480 Rust tests pass on the merge (verified locally).
- **Owner-feature routes are loopback only** (lead's call). The JS also let a
  sidecar session read them; the house rule says log-derived data stays
  local, so the Rust server refuses other peers with 401.
- **Routes use a leading slash:** `Action::Navigate("/profiles/<pk>")`.
- **Gaps carried:** "Open in Chat" from a profile does not fill in the peer;
  the `#fleet?id=` deep link, the own-profile settings modal, "My notes" and
  the fallback peering string are not ported; uploads near the 32 MiB cap
  may outlast the bridge's 10 s request timeout (raise it for uploads in
  Wave 3); search hits for a tab the shell lacks show "Unknown page".
- **Flake watch:** gc-screens-identity `wallet_send_confirms_before_posting`
  failed once in one local full run and passed on every rerun.

## Wave 2c notes (2026-12-02)

- **Merged:** gc-insights (deaths, shards), gc-ledger (ledger, mining
  calculator), gc-screens-places (Map, location page, `LocationPicker`) and
  the integration branch (server serves the SPA shell, overlay page and map
  files; Library delete via the shell; `Cx::active_tab`; contract signing;
  Windows release build in CI). 402 Rust tests and the 13 sidecar Node tests
  pass on the merge (verified locally).
- **Signing shape (lead's call, Neo can overrule):** the narrow sidecar route
  `identity/sign` replaces the planned `Action::SignMessage`; see item 12.
- **Tab order:** Home 0, Missions 10, Deaths 14, Ledger 16, Map 20, Files 30,
  Groups 40, Fleets 50, Mining 55, Chat 60, Wallet 70, Library 90, Shards 95
  (Advanced or capture on). That is many tabs; grouping waits for Neo's eye.
- **Map needs the sidecar.** It stays hidden while the sidecar is down,
  because every map read comes from the sidecar's catalog (the JS showed it
  to signed-out web visitors, a case the desktop app does not have).
  Tiles are read from the app folder on disk (`GC_MAP_ASSETS_DIR`, then the
  sidecar's app folder, then folders above the exe); an installed app
  finding them is inferred until Wave 3's installer.
- **Insights storage** is append-only JSONL under `insights/`; exports go to
  a picked folder (no save dialog yet). Times show in UTC for now
  (local time since Wave 2d).
- **Ledger:** pairing is per source (live log, each archive, each replay);
  a later answer upgrades an `Unknown` row (the JS did not). The wiki
  catalog fallback for place names is not ported (`set_location_fallback`).
- **Still open:** contracts with more than one authority (item 12); the
  3D explorer and member markers on the map; server routes for ledger,
  deaths, shards and mining (done in Wave 2d, see below).

## Wave 2d notes (2026-12-02)

- **Owner-feature routes in gc-server** (server.md section 2.7): deaths,
  shards, ledger and the mining reference, each with and without the
  `/services/star-citizen` prefix, in the JS JSON shapes. gc-server
  defines small traits (`gc_server::features`) and does not depend on the
  feature crates; `gc_app::assemble` now returns `(Registry, Observers,
  ServerFeeds)` and `Runtime::start` fills `ServerConfig::features` once
  gc-core runs. Rescan and ingest go through gc-core's new `Replayer`
  (`Core::replayer()`: start, 409 when one runs, wait up to 5 minutes, then
  202 `running`). Verified: route tests with fakes and one end-to-end test
  on the real core, observers and server. Inferred, not tested: the web
  dashboard's own Deaths and Ledger tabs against these routes (no browser
  run).
- **Live catch-up retry** in gc-core (open item 13): bounded, backed-off
  retry of a live catch-up that ended early; zero work once caught up.
- **Insights times in local time:** the Deaths and Shards screens show
  times in this machine's local time (gc-core's
  `local_utc_offset_minutes`, now public, read at draw time); stored
  values, the HTTP answers and the Markdown and CSV exports stay UTC, as
  in the JS. One offset for all rows, so a time from the other side of a
  daylight-saving change is an hour off (the same limit as open item 8).
  Verified by unit tests with fixed offsets and the screen test under
  three time zones.
- **Local only:** these routes answer 401 to a non-loopback peer, because
  gc-server cannot check a sidecar session (the JS accepted one). Small
  additions outside gc-server for this: `gc_insights::http` (JSON shapes),
  `install` in gc-insights and gc-ledger returns its shared state, and the
  ledger counts files per replay (`State::replay_files`).

## Wave 3 updater notes (2026-12-02)

- **gc-update** (new crate): opt-in updater, off by default (Settings >
  Updates). Feed: GitHub "latest release" JSON, default the fork's GitHub
  Releases, URL is a setting (https only). One low-priority thread that
  sleeps on a channel; first automatic check no sooner than 5 minutes after
  launch, then at most once a day (`updates/state.json`), deferred while a
  live log line arrived in the last 10 minutes (the "game busy" signal is
  that proxy, inferred, not a process check). "Check now" runs at once.
- **Verification:** exactly one `.msi` asset plus `<msi>.sig`; Ed25519
  (strict) over a short text binding the version and the MSI's SHA-256, so
  a signed old MSI cannot be re-tagged as new. Refused: placeholder key
  (checked before any download), bad signature, downgrade, draft or
  pre-release, non-https, asset hosts other than the feed's (GitHub API
  feed: `github.com`), redirects except to the same host or GitHub's asset
  CDN hosts, more than 5 redirects, MSI over 256 MiB (declared or
  streamed), feed over 1 MiB, signature over 1 KiB. Verified (tests against
  a fake loopback server; plain http is allowed for loopback in test builds
  only). Not tested against the real GitHub API or CDN (nothing published).
- **Apply:** the verified MSI waits in `<data>/updates`; toast "Update ready,
  restart to install", a header button and Settings > Updates. Only the
  click verifies again (hash and signature), closes the window and, after
  services stop, runs `%SystemRoot%\System32\msiexec.exe /i <msi> /qb`.
  Per-user comes from the MSI itself (installer crate). The msiexec run is
  inferred only (Windows; not run in the container).
- **New dependencies:** `ed25519-dalek` 2 (nothing in Cargo.lock had
  Ed25519) and `ureq` 3 with rustls and the webpki root store (no HTTPS
  client was in the lock; pulls rustls, ring, webpki-roots).
- **sign-release:** a bin in gc-update, wrapped by `rust/tools/sign-release`
  (keygen, sign, verify). Tested with a throwaway key in a temp folder; no
  key committed.
- **gc-bridge:** the request timeout is now per request: bodies of 256 KiB
  or more get 4 s more per MiB, capped at 5 minutes (a 32 MiB file as
  base64 gets about 3 minutes); small requests keep 10 s. Closes the Wave
  2d gap on large uploads. Verified with a delayed fake sidecar.

## Findings to carry (verified in code, effect on SNOWFLAKE inferred)

- History and cursors are saved together after the whole archive sync; if
  the history rename fails, cursors are never saved and the next launch
  re-reads the archive.
- Windows launch scans drives C to Z and walks the log folders on the main
  thread.
- Opens at login with `--hidden` by default.
- With the default push-to-talk setting, every Windows launch starts
  PowerShell, compiles a small C# helper (`Add-Type`) and then polls the
  keyboard every 40 ms for as long as the app runs
  (`functions/voicePttPollWin32.ps1`, started from `main.js`). Linux uses a
  different path.
- In the packaged app the Fabric sign-in gate on tabs is skipped; it applies
  only in the browser build.

## Review fix round (2026-12-03)

- Finding 1
  - 2026-12-03, gc-core `worker.rs`: a log the game moved into `logbackups`
    is marked covered only after it was read to its end with no failure.
    If the app closes or a read or database write fails first, the live
    identity and the cursor inside the moved log are kept, the new
    `Game.log` is not started, and the next try resumes the moved log: the
    live catch-up retry timer (open item 13 now covers this step) or the
    next start. Meanwhile the archive pass skips that file. Verified by
    `gc-core` tests `closing_while_settling_a_rotated_log_loses_nothing`
    and `failed_write_while_settling_a_rotated_log_is_retried` (2,354 of
    2,354 lines and heat stored once; before the fix 254 and 104).
  - Found while fixing it (verified): the stored cursor after a batch could
    be past lines the reader still held from its 64 KiB read, so any stop
    between batches (archive or live) skipped those lines. The cursor is
    now the end of the last line in the batch. Verified by
    `closing_mid_archive_file_loses_nothing` (before: 1,760 of 2,350).
  - Inferred, not tested: a moved log that stays unreadable (not just
    busy) now holds the live log's history back until it can be read; the
    retry gives up after its attempts and reports it in `historySync.error`.
- Finding 5
  - 2026-12-03, gc-store schema version 2 and gc-core `worker.rs`: the live
    log's identity and the list of moved logs already read (were
    `live-log.json`) are now two tables, `live_log` and `covered`, written
    in the same transaction as the batch they belong to
    (`Store::ingest_with`): the new log's identity with its first stored
    batch, the covered mark with the batch that finishes the moved log.
    Version 1 databases gain the two tables on open (same migration path as
    before, `PRAGMA user_version`). An existing `live-log.json` is imported
    once, only into empty tables, then renamed `live-log.json.imported`.
    Verified by `gc-core` tests
    `losing_the_live_log_file_does_not_double_count` (before: lines 26 for
    20), `a_kill_after_the_new_logs_first_batch_does_not_double_count`
    (before: 45 for 31; the kill is simulated by a test hook that stops the
    store thread writing, not a real process kill) and
    `an_old_live_log_file_is_imported_once`, and `gc-store` tests in
    `tests/live_bookkeeping.rs` (refused batch writes no bookkeeping,
    version 1 upgrade keeps rows, import only into empty tables).
  - Not changed: an older app opening a version 2 database refuses it
    ("schema version 2 is newer than supported 1"), as for any bump.
- Finding 6
  - 2026-12-03, gc-core `worker.rs` and gc-store `Store::finish_session`:
    the followed live log's session row is no longer written when a
    catch-up reaches the end of the file (usually before the login line,
    so it was stored under "unknown"). It is written when the file is
    finished, that is when the game moved it into `logbackups` and it was
    settled, or when the app closes and the pilot is already known.
    Archive files, other channels' logs and the golden outputs are
    unchanged (they still write at end of file). While the game runs, the
    current session is not in the counts yet; the Electron app counted it
    only at its next start (inferred from the review's reading of the JS).
    Verified by `gc-core` tests
    `a_session_started_while_running_is_stored_under_its_pilot` (before:
    two sessions under "unknown"),
    `closing_the_app_stores_the_live_session_once_its_pilot_is_known`, and
    `gc-store` test `finish_session_waits_for_the_pilot_and_writes_once`.
    Four existing gc-core tests now expect the live log's session only
    once it is finished (`live_reference_counts`).
- Finding 2 (2026-12-03, fix-ui): the window now hears "sidecar down" only
  after 3 missed health checks in a row (`HEALTH_MISSES_BEFORE_DOWN`, same
  as gc-bridge's restart threshold), so one slow answer no longer hides the
  Fabric tabs. An exit gc-bridge reports itself still counts at once. When a
  gate hides the player's tab, the shell parks that tab with its open pages
  and returns the player to it when it shows again, unless they navigated
  meanwhile. Verified by `health_down_only_after_misses_in_a_row`,
  `health_reports_up_after_a_reported_exit` and
  `sidecar_outage_returns_player_to_their_tab_and_page`.
- Finding 7 (2026-12-03, fix-ui): `Poller::tick` now takes the egui
  context and schedules one redraw for when it is next due (one interval
  on while a request is out, never under 250 ms), so every shown sidecar
  screen refreshes while the window is untouched. Nothing is scheduled once
  a screen is no longer drawn, so an idle window with no sidecar screens
  stays asleep. The signature change makes every caller schedule; the
  social helper `util::tick` no longer adds its own. Verified by
  `poller_schedules_its_next_redraw` and
  `bell_and_peers_schedule_their_next_refresh`; idle CPU impact inferred
  (at most one frame per shown poller interval, the shortest being 2 s).
- Finding 8 (2026-12-03, fix-ui): the Chat tab's message box (global and
  group channels share it) and the global chat dock ask for keyboard focus
  again after Enter, since egui drops it on Enter. The onboarding and ledger
  fields that also submit on Enter are forms, not chat, and are unchanged.
  Verified by `chat_box_keeps_focus_after_enter` (also sends a second
  message with no click) and `dock_box_keeps_focus_after_enter`.
- Finding 3 (2026-12-03, gc-bridge, gc-server, gc-app): the bridge now
  starts Node with `PORT=0` and sends nothing, health checks included, until
  the child prints its own `listening on http://127.0.0.1:<port>/` line on
  stdout; the port is cleared when that process ends, so each restart gets a
  new port and no request ever goes to a port the child did not report.
  gc-server asks `Sidecar::live_port` per request (`SidecarConfig::live_port`)
  and forwards nothing while there is none. Verified by
  `a_squatter_on_the_requested_port_never_gets_the_token`,
  `a_squatter_on_the_old_port_after_a_crash_gets_nothing` (both failed
  before: the squatter got the token and the xprv) and
  `the_proxy_follows_the_sidecars_live_port_and_never_a_stale_one`. Inferred:
  the real relay prints that line with `PORT=0` (read from
  `LiveRelay._listenHttp`; the JS sidecar test already relies on it). A
  window of up to 100 ms remains between a crash and the bridge noticing it
  when stdout stays open (option b of the review, a challenge proof, would
  close it).
- Finding 4 (2026-12-03, gc-server): step 1, block. The web port no longer
  forwards routes that act with the identity's keys in Passport v2: all of
  `identity/` (with and without the prefix; the cluster sync ingests
  account data as the identity), the loopback delegate and mailbox
  (`/services/delegation…`, `/delegations…`: they link a signer to this
  identity), `/sessions/peer`, `bitcoin/send` (pays with the Hub admin
  token) and group withdrawal signatures (`GroupWallets.approve` signs the
  PSBT with the cosigner key; verified by reading). The withdrawal request
  and list still pass: they sign nothing. The web dashboard therefore can no
  longer sign withdrawals, send from the Hub wallet or show data-sync
  status; the Rust screens keep all of it over their own `Remote`.
  Verified by `identity_acting_routes_are_not_forwarded` (failed before:
  forwarded with the token).
- Finding 4 (2026-12-03, gc-server): step 2, allowlist. The web port now
  forwards only `WEB_ALLOWED` in `crates/gc-server/src/proxy.rs` (114 route
  patterns, each with and without the `/services/star-citizen` prefix, plus
  `/services/peering` and `/sessions/current` as written; 116 in all);
  everything else answers `404`, so a route upstream adds stays closed until
  someone lists it here. Why these: they are the sidecar routes the web
  dashboard (`components/*.js`, built into `assets/index.html`) and
  `overlay.html` call, found by matching the sidecar's route inventory
  (sync.py's extractor plus the relay's `${base}` patterns) against those
  files and reading each family by hand. Groups: settings, peers, presence,
  profiles, search, ships; groups, local groups, missions, applications,
  claims, broadcasts, inbox; fleets; chat, Fabric messages, Discord, group
  voice; locations, collection records, files, Document Exchange (list,
  read, publish, chunks, wants; not purchase or claim), notes; wallet and
  Bitcoin reads plus the regtest faucet; RSI lookups; the read-only
  linked-signers list. Left out because the dashboard does not call them
  (inferred from the source, not a browser run): sidecar health,
  `events` ingest, audit, group audit, validations, world view, Discord
  coordination and links, Fabric message pause and resume, push-to-talk,
  group RSI, Passport sign-in (`/sessions`, challenges; loopback callers act
  as the identity without it), and the routes refused in step 1. The Rust
  screens are not affected: they reach the sidecar over their own `Remote`
  (verified in `gc-app/src/runtime.rs`, `BridgeTransport`), so their calls
  were not added. Verified by `only_routes_the_dashboard_uses_are_forwarded`
  (failed before: an unknown route was forwarded) and the proxy unit tests;
  gc-server's other tests now use allowed paths (the `/ledger` fallthrough
  without features answers 404 instead of 503).

## Parity round (2026-12-03): group overlay, tray, auto-lock

- Group overlay (feat-overlay agent):
  - 2026-12-03, gc-overlay: the overlay can now draw a second view, the
    Electron overlay's "Primary group" (`assets/overlay.html`): group name
    (or "No primary group" and where to pick one), members online first
    with an online dot, ship and location when known, and the voice line
    ("Voice · not joined" unless the sidecar reports a joined room).
    `OverlayView` is `Stats` (default, today's view), `Group` or `Both`
    (counters, the group, then the lists, footer kept in view). It reads the
    sidecar's `GET /services/star-citizen/overlay/primary-group` answer with
    the JS overlay's own labelling rules; anything unreadable is one plain
    line, never an error dump. Not ported: the owner-only composition
    summary and mini map. Verified by the gc-overlay tests
    `group::tests::*`, `group_view_*`, `both_view_*` and
    `view_serde_round_trip_and_unknown_values` (all failed before).
  - 2026-12-03, gc-app: Settings > Overlay gets "Shows: My stats / Primary
    group / Both", saved as `overlay.view` in `app-settings.json` (serde
    default `stats`, so existing players see no change; an unknown value
    reads as `stats` and keeps the other settings). The group view polls
    `GET /services/star-citizen/overlay/primary-group` every 2.5 s (the
    Electron overlay's interval) with a gc-screen `Poller` ticked from the
    overlay's own frames, so it schedules its own redraw (review finding 7)
    and nothing is fetched while the overlay is hidden, the stats view is
    chosen, or the group cannot be shown. The overlay has its own `Remote`
    (one worker, gc-bridge `BridgeTransport`, the per-launch token) whose
    answers wake only the overlay viewport; it never uses the local web
    port. That route is on gc-server's `WEB_ALLOWED` list anyway (the
    Electron overlay page needs it), so nothing changed there. The shell
    passes a gate from the Groups tab's own gates (sidecar up, not Offline
    Mode, identity unlocked); otherwise the overlay shows one plain line.
    Stats changes no longer redraw the overlay while it shows only the
    group. Verified by `overlay_view::tests::*` (polling stops when
    hidden, plain error lines), `overlay_group_view_follows_settings_and_gates`,
    `overlay_settings_choose_the_view` and
    `overlay_view_round_trips_and_defaults_to_stats` (all failed before).
    Not run against a real sidecar with a real group (inferred to work
    from the route's code in `LiveRelay.getPrimaryGroupOverlay`).
  - 2026-12-03, docs: three headless pictures of the new views
    (`docs/screenshots/14b`, `14c`, `14d`), rendered by a feature-gated
    test (`cargo test -p gc-overlay --features snapshots`, same approach as
    gc-ui-kit's) with placeholder names over a dark stand-in for the game.
    Off by default, so CI's `cargo test` is unchanged. Not a real window
    over a game (verified render; look in a game inferred).
- Tray and auto-lock (feat-tray):
  - Tray (2026-12-03, gc-app): a system tray icon with hide to tray, ported
    from Electron's `createTray` and close handler (`main.js`). Tooltip
    "GoonCitizen", a click toggles the window, a double click shows it, menu
    Show GoonCitizen, Overlay (check item, follows Settings > Overlay), Quit.
    Closing the window hides it by default; Settings > General "Closing the
    window quits the app" turns that off. Quit closes the window for real,
    so services and the sidecar stop as before. No open-at-login entry is
    added. Crate: `tray-icon` 0.28 (Tauri's, same author as `muda`), on
    Windows and macOS only. Linux has no tray: it would need GTK and
    appindicator (CI apt packages and a GTK loop on its own thread) for a
    platform the game does not run on, so there closing quits and the
    setting is hidden; the same applies if the icon fails to start. Hidden
    window: the shell draws no screens, toasts or pollers, so nothing asks
    for frames; events are still drained (verified by
    `hidden_window_draws_nothing_and_stays_idle`). eframe 0.36.2 runs the ui
    of a hidden window only when something requests a repaint, at most
    every 100 ms (read in its `native/run.rs`; inferred, not measured on a
    real hidden window). Limits (inferred): on macOS eframe runs only
    `App::logic` for a hidden window, so turning the overlay on from the
    tray while hidden shows it when the window next shows; the Dock icon
    stays (Electron hides it). Verified by `gc-app/tests/tray.rs`; the tray
    code was compiled and linted for Windows and macOS targets in a scratch
    crate (the full app needs a C compiler for those targets).
  - Auto-lock (2026-12-03, gc-app): the identity locks after idle, default
    30 minutes, as Electron (`armIdentityAutoLock`, `identityAutoLockMinutes`
    in `main.js`; same choices, 0 = off, capped at a day). Setting:
    `identityAutoLockMinutes` in `app-settings.json`, shown as "Auto-lock
    after idle" under Settings > Identity & presence (the shell adds it
    under the identity crate's section, so it shows while that section
    does, that is with the sidecar up). Idle: Electron counts from unlock
    and each signing use, not system idle; the Rust app cannot see signing
    uses (the sidecar signs), so it counts from unlock and from keyboard,
    click, scroll or touch input in its window (not mouse movement),
    reported at most every 10 s, so it may lock up to 10 s early. The
    countdown runs on its own thread that sleeps until the deadline (no
    polling) and locks through the existing path (`HostCmd::Lock`'s body:
    sidecar lock, pending key dropped, `AppEvent::Locked`, so the unlock
    prompt shows) and a toast. Verified by `gc-app/tests/autolock.rs`
    (fake clock, input resets, 0 never fires, fires once, thread, shell
    input and the setting). The runtime wiring (events into the timer,
    the timer into the lock path) is read in code, not run end to end
    (inferred). Key material: after a lock Rust keeps none; while unlocked
    gc-bridge keeps one zeroizing copy to re-unlock after a sidecar
    restart, and `Sidecar::lock` drops it before its HTTP call (read in
    code, inferred).

## Voice round (2026-12-03): group voice and push-to-talk

- Voice core (gc-voice settings, gate, roster, client, session):
  - Settings (2026-12-03): `gc_voice::settings` ports
    `functions/groupVoiceSettings.js` (defaults push-to-talk, Shift+Tab,
    VAD (voice activity detection) sensitivity 0.12 clamped 0.02..1;
    string and object binds; labels; key matching and release). JSON keys
    are the sidecar's. Persistence: Electron saves the whole object as
    the sidecar settings key `voice` with `PUT /settings/voice {value}`
    (Settings.js `putVoice`); the sidecar sanitizes it, stores it in the
    Fabric Store and applies it live, and returns it as `settings` in
    `GET /services/star-citizen/voice` and as `settings.voice` in
    `GET /settings`. The Rust side uses the same route
    (`VoiceSettings::persist_request`), so no local storage is needed.
    Not ported: `electronAccelerator` (Electron globalShortcut only).
    Verified by `gc-voice/tests/settings.rs` (the four Electron cases plus
    normalize, sanitize and JSON round trip).
  - Talk gate (2026-12-03): `gc_voice::gate::TalkGate` ports the
    renderer's send rule and `_vadTick` (50 ms samples, 220 ms hangover,
    threshold = sensitivity, inclusive, clamped 0.02..1). Deafen also
    releases the push-to-talk key (Electron `toggleDeafen`). Speaking is
    reported on edges of "transmitting"; difference from Electron, which
    in VAD mode publishes speaking even while muted: the Rust side never
    shows a muted operator as speaking. Verified by
    `gc-voice/tests/gate.rs`.
  - Roster (2026-12-03): `gc_voice::roster` reads the `GroupVoice`
    snapshot (`groupVoice.js` `snapshot` + `settings`), leniently (bad
    member rows dropped, missing fields defaulted), and the drained
    signals (rows with no sender or an unknown signal type skipped).
    `diff_roster` is Electron `syncMembers`: add unlinked remote members
    with `should_offer`, remove linked peers that left. A member row
    without `webrtcPeerId` gets one from its pubkey (Electron would skip
    it). Verified by `gc-voice/tests/roster.rs`.
  - Client (2026-12-03): `gc_voice::client` has one `VoiceRequest` per
    `groupVoiceClient.js` call (fetch, join, leave, signal, drain
    signals, speaking) plus `PUT /settings/voice`, with the same paths
    (group id URL-encoded like `encodeURIComponent`) and bodies.
    `RemoteVoiceApi` sends them over `gc_screen::Remote` and returns a
    pollable call, so nothing blocks; `testing::FakeVoiceApi` scripts
    answers (and can hold them). The sidecar's `POST /voice/ptt` is not
    used by Electron's renderer, so it is left out. `VoiceError` maps 401
    to "unlock your identity", 403 to members only, 409 "full" to room
    full, 503 to sidecar down. gc-voice now depends on gc-screen (for
    `Remote`) and gc-model. Verified by `gc-voice/tests/client.rs`
    (routes and bodies, a run over `FakeTransport`, error mapping).
  - Session (2026-12-03): `gc_voice::session::VoiceSession` ports the
    `ActiveVoicePanel` loop. Commands (join, leave, push-to-talk, mute,
    deafen, peer volume, save settings, refresh) and `tick(now_ms)`; while
    joined only: roster poll 1000 ms, signal drain 300 ms, mesh links from
    the roster diff, drained signals into the mesh (own echoes skipped),
    the mesh's signals out, microphone frames to the mesh only while the
    gate transmits (else dropped), received frames to audio unless
    deafened. Mesh and audio come from a factory on join and are closed
    and dropped on leave; out of voice `tick` does nothing and
    `next_tick_ms()` is `None` (20 ms while joined, since audio moves on
    ticks: run it on its own thread or a timer, not the UI frame rate).
    Decisions (inferred, not in Electron): speaking is re-published every
    600 ms while transmitting because the sidecar forgets a publish after
    800 ms (Electron publishes once per press, so a held key shows as
    speaking for under a second); a peer whose signal arrives before the
    roster lists it is kept 5 s (Electron drops it on the next roster
    sync); if the media cannot start the session leaves the room with the
    error (Electron stays joined without audio); `Refresh` resumes a room
    the sidecar is still in, as the Electron panel does on its first
    poll; settings read back from a poll do not undo a newer save. Errors:
    401 identity locked, 403 members only, 409 room full, 503 sidecar
    down (kept in the call; cleared when a poll succeeds), and the
    sidecar no longer listing us ends the call. `quit()` stops media and
    sends the leave for app exit. Verified by `gc-voice/tests/session.rs`
    (25 flows with a fake sidecar, mesh and audio); not run against the
    real sidecar, mesh or audio (inferred).
- WebRTC mesh (voice-rtc agent), new crate `gc-voice-rtc`:
  - 2026-12-03, library: str0m 0.26 (Sans-IO WebRTC, MIT/Apache, active)
    with its `rust-crypto` backend, not webrtc-rs. Why: no async runtime
    (one plain thread we start and stop ourselves, which is what the idle
    target needs), small API, no system OpenSSL. Catch: that backend still
    builds aws-lc (C, linked statically) for certificate generation (dimpl's
    `rcgen` feature), so a C compiler is needed (present on all CI runners
    and with MSVC); on Windows x64 we switch on aws-lc's prebuilt NASM
    objects (`aws-lc-rs`, feature `prebuilt-nasm`, Windows only) so no NASM
    install is needed (inferred: not built on Windows here). New crates:
    str0m and its tree (dimpl, sctp-proto, RustCrypto 0.11 crates beside the
    0.10 ones already in the tree, rcgen, aws-lc-rs/aws-lc-sys). A minimal
    release exe using the mesh is 5.7 MB stripped on Linux (measured once).
  - 2026-12-03, shape: `RtcMesh::new(MeshConfig { ice_servers, bind_ip })`
    implements `gc_voice::Mesh`. Default config: `STUN_URL`, bind all
    interfaces, advertise the default-route address as the host candidate
    (found by a UDP `connect` to a documentation-range address, nothing
    sent); `MeshConfig::loopback()` for tests. All peers share one UDP
    socket; one thread ("gc-voice-rtc") runs only while a peer exists and
    sleeps on the socket with str0m's next timer, at most 50 ms. Mesh calls
    take a short lock; offers, answers and candidate signals are made inline.
    Extras outside the contract: `is_running()`, `take_received_timed()`
    (with RTP time), `MAX_RECEIVED` (receive queue cap, oldest dropped).
  - 2026-12-03, behaviour as `VoiceMesh`: offer side from `should_offer`
    (sendrecv audio, opus/48000/2, minptime=10;useinbandfec=1, PT 111);
    unknown-peer signals create an answering link (contract; Electron's own
    code would offer there); our description goes out before our candidates;
    remote candidates before the remote description are queued (str0m would
    also accept them early); `.local` mDNS and TCP candidates are skipped.
    STUN: a minimal Binding client on the mesh thread (DNS off the caller),
    4 tries 500 ms apart, srflx trickled to every peer; `turn:` ignored.
    RTP time +960 per `send_audio`, one counter for all peers.
  - Verified (tests, offline, loopback, every signal through JSON):
    `gc-voice-rtc/tests/mesh.rs` (two and three meshes connect, audio both
    ways in order from the first packet, consecutive sequence numbers, RTP
    +960, unknown-peer answer, early candidates used, remove/close, thread
    stops when idle, closed mesh ignores work, unparsable offer fails),
    `tests/sdp.rs` (our offer has opus, actpass, fingerprint, ufrag, mid,
    sendrecv, rtcp-mux; a hand-written Chrome audio offer is answered with
    opus PT 111, DTLS fingerprint and active/passive setup; Chrome's
    candidate JSON incl. mDNS/TCP/end-of-candidates accepted),
    `tests/stun.rs` (fake loopback STUN server gives a trickled srflx).
    CPU measured once (release, Linux): 3 meshes / 6 links connected and
    silent 0.2 % of one core, talking 1 %, 0 after close.
  - Inferred, not run: interop with a real Chrome/Electron peer (no browser
    in this box: Playwright's browser download is blocked here). The Chrome
    offer fixture is hand-written in Chrome's current format.
- **Audio (`gc-audio`, implements `gc_voice::AudioIo`), 2026-12-03.**
  - Crates: `cpal` 0.18.2 for devices (needs ALSA headers on Linux, so
    the Ubuntu `test` and `perf` jobs install `libasound2-dev`;
    `golden-fresh` builds no Rust and is unchanged) and `opus` 0.4.0, whose
    `opusic-sys` builds libopus 1.6.1 from source with cmake (minimum 3.16,
    fine with CMake 4) and links it statically, on Windows MSVC, macOS and
    Linux. cmake ships on all three GitHub runner images (inferred; built
    here on Linux only). No resampling crate: a small windowed-sinc
    resampler with tests (`resample::tests`).
  - Opus: VOIP application, 32 kbps, in-band FEC with 10 % planned loss,
    20 ms mono 48 kHz frames (`codec::tests`, verified).
  - `input_level` is the renderer's `rmsFromTimeDomain` applied to our
    float frame after the same Web Audio float-to-byte step, so the VAD
    sensitivity (0.12 default) means the same loudness
    (`level::tests`, verified). It measures one 20 ms raw frame, not the
    browser's 512 processed samples (no echo cancellation or noise
    suppression here; inferred to matter only for noisy rooms).
  - Jitter buffer per peer: start at 60 ms, FEC from the next packet else
    concealment for a gap, 100 ms of concealment when dry then rebuffer,
    drop to 60 ms when over 200 ms behind, 1 s cap when nobody plays out
    (`jitter::tests`, verified with synthetic sequences).
  - Speaking from decoded energy: threshold 0.03 on the same scale
    (chosen, not tuned on real voices) with the renderer's 220 ms hangover;
    per-peer volume 0..2 linear (the renderer has none; 1 is unchanged);
    deafen keeps decoding so speaking still shows (`mixer::tests`).
  - Devices open at their default format; fallback is wanted (exact, then
    case-insensitive), then default, then first listed; one side missing
    starts listen- or send-only (`engine::tests` with `fake::FakeBackend`).
    Real devices were not opened (no hardware here; inferred).
  - Threads: only the device streams' own callback threads, which exist
    between `AudioEngine::start` and `stop`/drop; encode, decode and mix
    run inside those callbacks, so nothing polls while idle or running.
- Push-to-talk and voice widgets (2026-12-03, gc-ptt, gc-screens-voice):
  - Global push-to-talk (gc-ptt): Electron spawned PowerShell or Python to
    poll the key state (slow to start); `PttWatcher` polls in-process on
    one thread every 20 ms, only between `start` and `stop`/drop (stop
    wakes the thread at once and joins it). Reading key state never hooks
    or swallows input, so the game still gets the key. Windows:
    `GetAsyncKeyState`; macOS: `CGEventSourceKeyState` (HID state, as
    Electron); Linux: `XQueryKeymap` with libX11 loaded at run time
    (`x11-dl`, already in the lock file) when `DISPLAY` is set, otherwise
    `PttError::Unsupported` and the app keeps in-window keys
    (`egui_keys::InWindowPtt`). Held = main key plus at least one key of
    each required modifier group; other modifiers do not matter (Electron's
    pollers); in-window keydown needs the exact modifiers and any required
    key's release stops it (`matchesPttKey`, `pttComboReleased`).
    Verified: fake-source thread tests, code tables, and the real X11 path
    under Xvfb with xdotool (`x11_real_keys_follow_xdotool`, ignored by
    default because it needs an X server). Inferred: the real Windows and
    macOS sources (cross-linted only; the Windows not-held smoke test runs
    on the Windows CI runner).
  - Key tables: Windows and macOS as Electron `voicePttOsKeys.js`; macOS
    adds F1 to F12 (Electron fell back to a tap shortcut there). X11 uses
    fixed evdev keycodes + 8 (physical positions like `KeyboardEvent.code`;
    inferred to hold for every Xorg or XWayland server with the evdev or
    libinput driver). No mouse buttons: Electron's bind format and pollers
    support none, so none are added.
  - macOS permission (inferred, not run on a Mac): reading keys while
    another app has focus may need Input Monitoring on macOS 10.15 and
    later; `start` calls `CGRequestListenEventAccess` once when
    `CGPreflightListenEventAccess` says no, which shows the system prompt
    the first time; until granted the watcher reports not held.
    `gc_ptt::input_monitoring_allowed()` lets the app show a note
    (`MeView::ptt_note`).
  - Voice widgets (gc-screens-voice): a self-contained view model
    (`VoiceView`, `VoiceAction`) so the crate does not depend on the
    session; the app maps the session state in and the actions out. Added
    beyond the brief: `HoldToTalk(bool)` (Electron's hold button) and
    `OpenGroup` (its group button). Per-peer volume range 0 to 2 (1 = as
    received), an assumption until the audio crate says otherwise. Repaint:
    only while someone speaks (every 100 ms) or while the settings show
    the live meter during a call (every 50 ms); otherwise none, so the app
    must request a repaint when the session changes (verified by
    `idle_panel_does_not_ask_for_frames` and
    `live_panel_asks_for_frames_at_a_slow_pace`). Screenshots 15a to 15g
    are headless renders of the widgets alone.
- App integration (2026-12-03, gc-app `voice` module):
  - Runtime: `VoiceRuntime` owns the `VoiceSession` on a `gc-voice`
    thread. Out of voice it blocks on its channel (no timer); while joined
    it ticks at `next_tick_ms` (20 ms; 50 ms while a request is in
    flight). The UI reads an `Arc<Mutex<VoiceState>>` and is woken only
    when that state changes; the input level counts as a change only
    while the Voice settings section is open (the meter). Voice requests
    go through their own `Remote` (2 workers) with no repaint callback,
    so the 300 ms signal drain does not repaint the window. `Remote` is
    already `Send`; no change was needed. Verified by
    `voice::runtime::tests::{not_joined_the_thread_does_no_work,
    ticks_while_joined_but_wakes_the_ui_only_on_change}`.
  - Push-to-talk: the runtime starts `gc_ptt::PttWatcher` only while
    joined in push-to-talk mode and stops it on leave, a mode change or
    quit (restarts it on a new bind); a watcher error (Unsupported,
    unmapped key) switches to the window's own keys (`InWindowPtt`) and
    the Voice settings show why. Stored bind stays
    `gc_voice::settings::PttBind`, converted through the Electron JSON
    shape (superseded the same day: one type, see "Voice gaps" below). Verified by `the_watcher_runs_only_while_joined_in_push_to_talk`,
    `without_global_keys_push_to_talk_falls_back_to_the_window`,
    `binds_convert_through_the_electron_shape`.
  - Media: `voice::media::real_factory` builds `RtcMesh::new(MeshConfig
    ::default())` (Electron's STUN) and `AudioEngine::start` on the saved
    devices (by name; gone means default), gain 1, threshold 0.03.
    Device changes apply on the next join (the running call keeps its
    devices). Devices are listed on a short-lived thread each time the
    Voice settings open. The meter is live only while joined; out of
    voice nothing opens the microphone (no test-mic engine). (Device
    changes and the test microphone: superseded the same day, see "Voice
    gaps" below.)
  - Late signals: a peer that left and then signals gets a link that the
    session removes after its 5 s grace window; already the case, pinned
    by `gc-voice` `a_late_signal_from_a_peer_that_left_leaves_no_dead_link`.
  - UI: Join/Leave voice sits above each `/groups/<id or slug>` page
    (the group page is in gc-screens-social, so the shell draws it;
    Electron has it in the group chat header). The active panel is a
    260 pt right-hand panel while joined or joining. Settings has a
    "Voice" section (sidecar up). The overlay's voice line comes from the
    session while joined, else from the sidecar as before. Settings saves
    are immediate except the sensitivity slider (saved 400 ms after it
    rests). Per-peer volume is kept in the app for the session (not
    persisted; superseded the same day, see "Voice gaps" below). Leave
    on quit: `Shell::logic` quits the runtime as soon as the close is a
    real quit (tray Quit, quitting close, update install),
    before the services stop. Verified by `tests/voice_shell.rs` and the
    end-to-end `tests/voice_e2e.rs`
    (`two_sessions_talk_over_a_loopback_mesh_with_push_to_talk`).
  - Idle cost (2026-12-03, verified locally on Linux, 256 MiB synthetic
    corpus, 2 launches, 60 s idle, no sidecar as in CI): idle CPU 0.01 %
    and 0 idle frames both before (ede59a8) and with voice wired in;
    steady memory 63.2/63.2 MB before, 65.9/62.8 MB after. The measurement
    mode attaches voice as the window does.
- Chrome interop for the WebRTC mesh (voice-chrome agent, 2026-12-03):
  - Verified here against Google Chrome for Testing 145 (headless, fake
    media, no audio device, no STUN) by `gc-voice-rtc/tests/chrome_interop.rs`
    (ignored unless run with `--ignored` and `GC_CHROME_BIN` set; without
    the variable it passes with a "skipped" note). A 127.0.0.1 HTTP server
    serves `chrome_interop.html`, a one-remote copy of `VoiceMesh` (same
    `RTCPeerConnection` calls, `ontrack` into an `<audio>`, signals
    `JSON.stringify`'d, `shouldOffer`), and carries the signals as
    `{toPeerId, signal}` / `{data:[{fromPeerId, signal}]}` rows. Each case
    passes when the Rust link is Connected, Rust gets 25+ packets from
    Chrome that libopus decodes (some non-silent) with consecutive
    sequence numbers, and Chrome's `getStats()` shows inbound-rtp
    `audio/opus` with 25+ packets and `totalAudioEnergy > 0` from a 440 Hz
    tone Rust encodes and sends with `send_audio`. Cases: Chrome offers /
    Rust answers, Rust offers / Chrome answers, each with plain host
    candidates (`--disable-features=WebRtcHideLocalIpsWithMdns` plus a
    granted fake microphone) and with mDNS-only host candidates (Chrome's
    default with no getUserMedia, an oscillator track; the test asserts
    every Chrome host candidate is `<uuid>.local`). All four link in about
    1 s; 3 of 3 full runs passed. No interop bug found, so no change to
    the crate. This supersedes the "Inferred, not run" line above.
  - mDNS: the mesh skips `.local` candidates (str0m cannot resolve them)
    and still links, because Chrome's checks to our host candidate make
    str0m learn a peer-reflexive one (verified, same machine). Inferred:
    the same holds on a LAN whenever our host or srflx candidate is
    reachable from the Electron peer; two mDNS-only peers that can only
    reach each other one way would need mDNS resolution, which we lack.
  - Test-only notes: Chrome decodes (and counts `totalSamplesReceived` /
    energy) only while the remote track plays, so the page attaches it to
    an `<audio>` as Electron does; `--use-fake-ui-for-media-stream` counts
    as a granted microphone and turns mDNS hiding off, so the mDNS cases
    leave it out. `opus` 0.4.0 (already in the workspace for gc-audio) is
    a new dev-dependency of gc-voice-rtc.
  - CI: the Ubuntu `test` job runs the four cases with the runner's
    `google-chrome` after the workspace tests (about 5 s once built; the
    step fails if Chrome is missing). Chrome runs with `--no-sandbox`
    (runners and root containers cannot use its sandbox; the page is ours).
- Voice gaps (2026-12-03, voice-gaps agent, gc-voice session, gc-app
  voice, gc-audio, gc-ptt, gc-screens-voice):
  - Audio that cannot start no longer leaves the room (matches Electron,
    which stays joined, silent, and shows the error). `MediaFactory` is now
    two makers, mesh and audio (`MediaFactory::new`), so the mesh links
    even when the audio fails; the call then runs on a no-op audio and
    `SessionSnapshot::media_error` says why (shown in the voice panel and
    Settings > Voice). A microphone that fails while the speakers open is
    a listen-only call with a warning (`gc_app::voice::media::start_audio`).
    Cleared on leave. Verified by `gc-voice` session tests
    `audio_that_cannot_start_stays_joined_and_says_why`,
    `a_listen_only_start_keeps_the_call_and_shows_the_warning`, and gc-app
    `a_microphone_that_cannot_open_starts_listen_only_with_a_warning`,
    `the_panel_shows_why_the_audio_is_off_while_still_joined`.
  - A microphone or speaker change in Settings > Voice during a call now
    applies at once: the session stops the call's audio and opens it again
    on the new devices (old devices closed first), keeping the WebRTC
    links, deafen and per-peer volumes; other settings changes, and the
    same devices again, restart nothing; out of voice nothing opens. A
    restart that works clears an earlier audio error. The session now
    keeps per-peer volumes for its lifetime and re-applies them to new
    audio and to a peer that comes back. Verified by
    `a_device_change_in_a_call_restarts_only_the_audio`,
    `a_device_change_out_of_voice_opens_nothing`,
    `a_device_change_that_fixes_a_failed_audio_clears_the_warning`.
  - Microphone test out of voice: Settings > Voice shows a "Test
    microphone" toggle while not in a call. On, the session opens the
    microphone alone (`AudioUse::MicTest`, `gc_audio::AudioEngine::
    start_input_only`, no speakers), ticks every 50 ms
    (`MIC_TEST_TICK_MS`) only to read the level (frames dropped, nothing
    sent) and the meter shows it against the VAD threshold. It closes when
    toggled off, when the Voice section closes (`VoiceUi::frame`), when
    joining voice or resuming a room, and on quit; a microphone change
    while testing moves the test to it. Off, nothing runs (no tick, no
    device). Verified by `the_microphone_test_opens_only_the_mic_and_shows_its_level`,
    `joining_voice_closes_the_microphone_test`,
    `a_microphone_test_that_cannot_open_says_why`, gc-audio
    `the_microphone_test_opens_only_the_microphone`, gc-app
    `the_microphone_test_opens_the_microphone_alone` and
    `the_microphone_test_runs_only_while_on_and_the_section_is_open`,
    widgets `settings_microphone_test_toggle_out_of_voice` and
    `the_microphone_test_meter_asks_for_frames_only_while_on`.
    Screenshot 15f re-rendered with the toggle (only 15f changed).
  - Per-peer volume is saved between sessions in `app-settings.json`
    (`voice.peerVolumes`, `gc_app::settings::VoiceLocalSettings`), keyed by
    the member's x-only pubkey (64 lower-case hex, from the roster pubkey,
    else from the `gv-` peer id), so `02`/`03` and x-only forms share one
    entry; volume 1 removes the entry. Not sent to the sidecar (Electron
    has no per-peer volume to share it with). `VoiceUi` applies a saved
    volume when the member shows up in a call; the shell saves on change
    through the settings writer (which coalesces a slider drag). Verified
    by `per_peer_volume_is_saved_by_pubkey_and_comes_back_next_session`
    (voice_shell), `peer_volumes_round_trip_and_old_files_load`,
    `volume_keys_are_the_x_only_pubkey`, and gc-voice
    `a_peer_volume_holds_when_the_peer_leaves_and_comes_back_and_across_calls`.
  - A group page opened by its slug now shows Leave voice for the room
    we are in (it showed Join when the room was joined from the id's page
    or resumed). New `gc_screen::Screen::record_id` (default `None`; a
    defaulted trait method, nothing else changes): the group page returns
    the loaded group's id, and the shell gives that id to the join button
    (`VoiceUi::button_group_for(key, page_id)`), so the button compares by
    id and Join joins by id; before the page loads it falls back to the
    old key match. Verified by gc-screens-social
    `a_group_page_opened_by_slug_reports_the_group_id` and voice_shell
    `a_group_page_opened_by_slug_shows_leave_for_the_room_we_are_in`,
    `joining_from_a_slug_page_uses_the_group_id`.
  - One push-to-talk bind type: `gc_ptt::PttBind` (gc-ptt has no heavy
    dependencies, so gc-voice now depends on gc-ptt; the other way round
    would pull gc-screen and egui into gc-ptt). `gc_voice::settings`
    re-exports it with `KeyEvent`, `key_label`, `normalize_code` and
    `MODIFIER_CODES`; the JSON round trip in gc-app (`to_ptt_bind`,
    `from_ptt_bind`) and its test are gone. The merged type keeps
    gc-voice's stricter port where the two differed: JS truthiness for
    `code`/`key` (a number code is kept as text) and `keyLabel`'s exact
    `Key[A-Z]`/`Digit[0-9]` rule (gc-ptt labelled `Key3` as `3`); fields
    in Electron's order `{shift, alt, ctrl, meta, code}`. `sanitize` and
    `from_value` are the same function. Verified by gc-voice
    `the_stored_bind_is_the_push_to_talk_crates_bind` (did not compile
    before) and the existing gc-voice settings and gc-ptt bind tests.
- Windows test crash (2026-12-03): CI run 47088325711's Windows `voice_shell` test binary died with an access violation after two tests opened Settings > Voice, each listing the real audio devices through cpal on a runner with no sound hardware. Fix: the device listing is injectable (`VoiceUi::with_device_lister`; tests pass a fixed list and never touch the audio driver) and real listings are serialized by one lock. That real concurrent listing caused the crash is inferred from where it stopped (the only native audio code those tests reached); the next Windows CI run checks the tests.

## Round 5 (2026-12-03): low findings and stability tracking

- Data-path low findings 9 to 12 (branch `round5/data`):
  - Finding 9 (2026-12-03): each line observer (deaths, shards, ledger,
    places, fleets, files) runs inside `catch_unwind` (`gc_core::observe`).
    A module that panics is switched off until restart (its state may be
    half-updated), the store and the other modules keep going, a
    `gc-core: module X switched off ...` line goes to stderr, the monitor
    lists it under `historySync.modulesOff` (and `historySync.error`), and
    the app shows an error toast (`Observers::on_fault`, wired in
    `gc_app::runtime`). A switched-off module is not replayed. The panic is
    caught inside the module's lock, so the lock is not poisoned for the
    screens that read it. Verified by gc-core
    `a_panicking_observer_is_switched_off_and_history_keeps_saving` and
    gc-app `a_module_that_panics_is_reported_to_the_window` (both failed
    before).
  - Finding 10 (2026-12-03): every other channel's `Game.log` that the
    archive pass reads (role Live, not the followed log: PTU, another
    install) now gets the followed log's rotation check. Its identity (file
    id and first line) is stored per path in a new `channel_logs` table
    (gc-store schema version 3, written with the batch it belongs to). At
    discovery a changed identity, header or a shrunk file means the game
    moved it: the moved copy in that channel's `logbackups` (found as
    `finish_rotated` finds it) is read from that channel's cursor under the
    channel's key, marked covered in the batch that finishes it, and left
    out of the pass under its own name; then the new file is read from 0.
    A settle that ends early leaves the channel's file alone that pass, so
    the next pass resumes it. Not handled (inferred, as before): a channel
    whose identity was never stored (a database from before this change,
    on its first rotation), and a channel whose `Game.log` is missing
    altogether when the pass runs; both read the moved copy in full once.
    Schema version 3 means an older build refuses the database. Verified
    by `another_channels_rotated_log_is_not_counted_twice` (280 lines
    stored for 180 before).
  - Finding 11, deaths (2026-12-03): gc-core's `ObservedBatch` has a new
    `end_of_file` flag, set on the batch that finishes a closed file
    (archive file, moved log, including the followed log's moved copy;
    never a `Game.log`; on a replayed file's last non-empty batch). Such a
    batch reaches observers even with no lines. The deaths observer then
    flushes that file's detector and saves what it held; before, an
    archive file's open death waited for the next archive file to start,
    which never happens for the last file of a pass, so it was never
    saved (lost on a crash or a normal close alike). Verified by gc-insights
    `a_death_open_at_the_end_of_the_last_archive_file_is_saved_there`
    (0 reports saved before, 1 after).
  - Finding 11, journals (2026-12-03): `Journal::append` checks once per
    journal (first append) whether the file ends with a newline and starts
    a new line if a crash left half a line, so the next entry is not glued
    to the broken one (deaths and shards journals). Verified by
    `an_append_after_a_crash_mid_line_starts_on_a_new_line` (entry 3 lost
    before).
  - Finding 11, ledger (2026-12-03): the core's bookmark is past a batch
    before the ledger saves it, so unsaved ledger rows are lost on a crash.
    Saves now come: at once when the core reports the end of an archive
    file (`end_of_file`; that file's unanswered requests are settled as
    Unknown then too, instead of after 5 s idle or at the next file); within
    `SAVE_SOON` (500 ms) of a live change; within `SAVE_EVERY` (2 s, as
    before) of other archive changes, now also when no more lines come
    (before, a throttled change waited for the next batch or a clean
    close). A small `gc-ledger-timer` thread does the delayed save; it
    blocks while nothing is due (no polling), is not joined, holds the
    ledger only weakly and ends with it. The speed test's generated logs
    have no shop lines, so its archive pass saves nothing (inferred from
    gc-perf's generator). Not done: the review's option of a per-source
    ledger bookmark with replay, so up to `SAVE_EVERY` of archive rows can
    still be lost mid-file on a crash (inferred). Verified by
    `a_live_change_is_saved_soon_without_more_lines` and
    `an_archive_files_rows_are_saved_when_it_ends` (both failed before);
    `backfill_live_and_replay_build_the_ledger` now expects the Unknown row
    after the archive pass rather than only after a replay.
  - Finding 12 (2026-12-03): the Electron app keeps its history in
    `<appData>/GoonCitizen/stores/gooncitizen/history.json` (+
    `log-cursors.json`) when installed (`build.productName` in
    package.json, `main.js`, `functions/storePaths.js`), or under
    `<appData>/@rsi/star-citizen` when run from source (the package name);
    `appData` is `%APPDATA%`, `~/Library/Application Support` or
    `$XDG_CONFIG_HOME` / `~/.config`. Both come from the identity crate's
    `electron_user_data_dirs`, now public. The installed name is inferred
    from electron-builder's behaviour, not run here. UI: one section in Settings > Data folder,
    "Import the Electron app's history", then an explanation with "Import
    at next start" or "Cancel". Nothing in that folder is looked at before
    that yes; the yes only checks that `history.json` is there and saves
    the folder in `app-settings.json` (`electronImport`). At the next start
    the core (`CoreConfig::electron_history`) reads both files without
    changing them and replaces the store's history in one transaction
    (`Store::replace_with_legacy`; the logs are then read again past the
    imported bookmarks); the window gets the outcome, clears the request
    and marks it done (`electronImported`), so it runs once. A store that
    already holds an imported history refuses it. At the next start rather
    than at once, so the running core is not swapped under the screens.
    The deaths journal and the ledger keep their own files and are not
    touched. Verified by gc-store `replace_with_legacy_swaps_the_history_once`,
    gc-core `an_electron_history_is_imported_once_and_only_when_asked`,
    gc-app `the_electron_history_is_imported_only_after_the_players_yes`,
    `the_electron_import_can_be_cancelled_and_a_missing_history_says_so`,
    `an_asked_electron_import_reaches_the_core_and_its_outcome_the_window`
    and `the_electron_history_is_found_under_its_stores_folder` (all failed
    to build before).
- Security lows and Passport leftovers (branch `round5/sec`):
  - 2026-12-03, review finding 13: gc-server now checks every method for
    cross-site use, not only writes. Refused: `Sec-Fetch-Site` of
    `cross-site` or `same-site`, a foreign `Origin`, or (older browsers
    with no `Sec-Fetch-Site`) a foreign `Referer`. Kept: a top-level page
    load (`navigate` + `document`) of a dashboard page only, so a link
    still opens the dashboard but a navigation to an API path is refused;
    same-origin, typed URLs, native clients (no such headers) and
    configured origins such as `capacitor://localhost`. An origin equal to
    `http://<Host>` now counts as same-origin, so the opt-in LAN bind works
    for a browser on another device (writes from it were refused before).
    Verified by gc-server tests
    `cross_site_requests_are_refused_except_top_level_page_loads` and
    `lan_dashboard_is_same_origin_by_its_host` (both failed before).
  - 2026-12-03, review finding 15: every action in `rust.yml` is pinned
    by its full commit SHA with the tag in a comment (checkout, setup-node
    and upload-artifact v4, setup-python v5, Swatinem/rust-cache v2, its
    annotated tag peeled to the commit, dtolnay/rust-toolchain `stable`
    branch, whose `toolchain` input still defaults to stable at that
    commit). SHAs looked up with read-only `git ls-remote`, because
    `gh api` was not allowed for those repositories in this session; each
    commit's `action.yml` fetched to confirm. A new Linux step in the test
    job fails when a `uses:` line is not pinned (verified: it listed all
    20 lines before the change and passes after, run locally). Only
    `rust.yml` was changed; `upstream-drift.yml` (finding 14, on
    `master`) and a Dependabot file for bumps are left for Neo.
  - 2026-12-03, review finding 16: gc-bridge tells an installed build from
    a development one by the bundled Node runtime next to the exe
    (`node/node.exe`, the MSI layout; the same marker `locate_node` uses).
    An installed build now accepts only `<exe dir>/app` and reports the
    app folder missing otherwise; it no longer climbs to parent folders or
    tries the working folder. Development builds keep the search.
    `GC_SIDECAR_APP_DIR` and an explicit config still win in both (the
    user sets those). The web assets lookup in gc-app goes through the
    same function. Verified by gc-bridge
    `an_installed_build_accepts_only_its_own_app_folder` (it found the
    planted root `app` before the fix).
  - 2026-12-03, Passport leftover: `gc_screen::Action::Unlock` and
    `HostCmd::Unlock` gained `account` and `network`; the identity screens
    take them from the same key file they decrypt (`UnlockedKey`), and the
    runtime builds the bridge's `IdentityKey` with them. `None` keeps the
    sidecar's defaults, as before. Verified by gc-screens-identity
    `unlock_carries_the_files_account_and_network` (did not compile
    before) and gc-app `fake_sidecar_gates_unlock_ingest_proxy_and_stop`,
    whose fake sidecar now records the unlock body's account and network.
  - 2026-12-03, Passport leftover: Electron's `Wallet.js` on
    `feature/passport` draws `GroupBitcoinPanel` inside each group row, so
    the Rust Wallet tab now does the same with
    `gc_screens_social::group_wallet::GroupWallet` (one per group, its
    withdrawal list polled every 15 s like the group page, the vault
    re-read after a request or a signature) rather than linking to the
    group page. gc-screens-identity now depends on gc-screens-social for
    it (no cycle). The row keeps name, k-of-n, mode and, with bitcoin on,
    the balance. Verified by gc-screens-identity
    `wallet_group_rows_use_the_group_withdrawal_panel` (no withdrawal list
    was requested before).
  - 2026-12-03, Passport leftover: upstream removed `fabricShareEncoding`
    (no JS reads or writes it; shares are always `fabric:` links). The
    Rust "Share encoding" settings section did nothing but write it, so
    the section is removed rather than kept as a dead control. Nothing in
    Rust reads the key; an older settings file that holds it loads as
    before (the sidecar owns the file). Verified by gc-screens-identity
    `no_settings_section_writes_the_removed_share_encoding` (failed
    before); `settings_put_then_settings_changed` now uses a Privacy
    switch.
  - 2026-12-03, Passport leftover: the waiting pairing invitation shows
    as a QR code, as upstream `LinkedSigners.js` does (level M, one-module
    margin, 196 px, alt "Invitation QR code"). New crate `qrcode` 0.15
    (widely used, MIT or Apache-2.0) with default features off: encoder
    only, no image crate. The texture is made once per invitation, not per
    frame. Verified by gc-screens-identity
    `linked_signers_show_the_invitation_as_a_qr_code` and
    `invitation_qr_is_a_square_module_image_with_a_quiet_border` (neither
    compiled before). Whether a phone scans it was not tried (inferred).
    Not ported: the per-app account-sync rows, which need upstream's
    `mergeDeviceRows` and `chipsFor` (about 250 lines of merge and stage
    logic), more than a small change; the Account page keeps its summary.
    `FabricAccountVault` import stays open (needs a sidecar route).
- Finding 17, smaller screen issues (branch `round5/ui`):
  - Overlay position (2026-12-03): leaving the overlay's edit mode by any
    route (its own Done or Close, the Settings checkbox, turning the
    overlay off in Settings or the tray, or quitting while still in edit
    mode) now saves the position the overlay was moved to. Before, only
    Done saved it. Verified by `leaving_overlay_edit_mode_from_settings_saves_the_moved_position`,
    `hiding_the_overlay_in_edit_mode_saves_the_moved_position` and
    `quitting_in_overlay_edit_mode_saves_the_moved_position` (all three
    failed before), and `a_moved_overlay_position_comes_back_after_a_restart`
    (written, read back, placed). Not done: the overlay is not resizable
    (`with_resizable(false)`), so there is no size to save; a position on a
    monitor that is gone is not moved back on screen, because egui reports
    only the size of the monitor a window is on, not the monitor layout
    (Settings > Overlay > Reset position is the way back); a move is not
    saved if the app crashes while still in edit mode (saving during a drag
    could fight the drag). That the real window lands there is inferred
    (needs a real second window).
  - Stale answer after a filter change (2026-12-03): `gc_screen::Poller`
    now counts path changes (a generation number). A request remembers
    the generation it was sent for; one sent for an older path is dropped
    when it comes back, the new path is asked for at once, and the old
    path's answer is no longer shown under the new one (the screen shows
    "loading" for one round trip instead, as on first load). Applies to
    every `set_path` user: Wallet (new receive address, another
    identity), Messages filters, Discord refresh. Verified by
    `poller_ignores_an_answer_for_the_old_path` (failed before: the old
    address was shown under the new path).
  - Large uploads stalling sidecar screens (2026-12-03): the cause was the
    main `Remote` (two worker threads shared by every screen,
    `runtime.rs`): two file uploads, each allowed minutes by gc-bridge,
    took both, so Chat, presence and the rest waited. Now a request whose
    body is 256 KiB or more (`UPLOAD_LANE_BYTES`, the same line gc-bridge
    uses for its longer upload timeout) goes on its own upload lane, one at
    a time (`UPLOAD_LANES = 1`, a bounded lane: a second upload waits for
    the first, never for the small-request workers). The lane's thread
    starts with the first upload, so idle cost is unchanged. Verified by
    `two_large_uploads_do_not_stall_other_requests` (failed before: the
    small request waited behind both uploads) and
    `uploads_go_one_at_a_time_on_their_own_lane`, on a fake transport whose
    uploads hang until released.
  - Changed game log path (2026-12-03): kept "applies after a restart"
    rather than switching the log follower live. Decision: switching live
    means stopping gc-core's live thread alone, settling the old live
    file's session row and cursor, resetting the monitor and making the
    engine's log path changeable; that is the history-saving code findings
    1, 5 and 6 just fixed, so it is not worth the risk for a rare setting.
    Instead Settings > Game log now says, in place and for as long as it
    holds, "Saved. The app reads the new game log after a restart." with a
    "Restart now" button (a toast says it once too). The button closes the
    window for real (not to the tray); once the services have stopped,
    `main` starts the same program again with the same arguments
    (`gc_app::restart_command`). Putting the path back to the one in use
    removes the prompt. Verified by
    `a_new_log_path_says_a_restart_is_needed_and_offers_one` (did not
    compile before: no restart existed), `the_log_path_in_use_needs_no_restart`
    and `restart_runs_this_program_with_its_own_arguments`. That the new
    copy starts on a real desktop is inferred (not run here); if the
    services take longer than the 2.6 s shutdown budget the new copy starts
    anyway, as the old one is about to exit.
  - Keyboard and screen-reader gaps (2026-12-03): tests now walk the
    accessibility tree (AccessKit, through egui_kittest) for controls a
    screen reader would announce with no name or only a symbol; static
    text is left out. Fixed: table rows are named after their cells and
    report selected or not; tabs and table rows draw the kit's focus ring
    (`widgets::focus_ring`, the one buttons already drew) when Tab reaches
    them; Back works from the keyboard with Alt+Left, and with Escape when
    no text box, popup or the Settings window wants the key; the Game.log
    path, release feed, snapshot interval and limit fields are labelled by
    their visible labels; the overlay opacity and mining safety margin
    sliders now carry their own text (shown to the right of the slider,
    the usual egui layout, so the number box is named too); the mining
    laser and module pickers, the new fleet name field (named even once it
    holds text) and the fleet "+" and "−" buttons ("One more <ship>",
    "One fewer <ship>") have names. Verified by gc-ui-kit
    `every_gallery_control_has_a_name`, `tabs_take_keyboard_focus_and_show_it`,
    `table_rows_have_a_name_and_show_keyboard_focus`; gc-app
    `escape_and_alt_left_go_back_from_a_page`,
    `escape_in_settings_does_not_leave_the_page`,
    `shell_and_settings_controls_have_names`, `every_app_tab_names_its_controls`;
    gc-screens-fleets `create_then_add_bump_and_remove_ships`; and
    gc-screens-local `home_with_data_names_its_controls` (passed before
    too: Home was already named). Each of the others failed before.
    Not done: egui has no tab index, so the chat dock (a side panel, which
    egui must lay out before the page) comes before the page in Tab order;
    `FAINT` text contrast (about 3.5 to 1) is left for the look-and-feel
    decision; the voice sensitivity slider's number box is still unnamed
    (only the slider is). The tab audit covers every tab with no data;
    screens full of data were checked only for Home and the fleet page.
    The focus ring's look on a real screen is inferred (the tests check
    that it is painted around the focused control).
- Stability tracking (2026-12-03, branch round5/stability):
  - Sources: the crash signal (`<Channel Process Disconnection>`, cause 30013) and the cause-to-category map come from the fork's `feature/stability-session-health`; the per-build and ship-usage rollups (ship hours as hour-bucket presence) from `feat/stability-ship-usage`. Both read with git show only. Neither branch's player-id (GEID) or nickname capture was kept: the rule reads cause, reason, host type and uptime only. Verified by gc-parse `the_rule_keeps_no_player_id_or_name` and gc-stability `nothing_personal_is_stored`.
  - The rule lives in `gc_parse::stability`, called by the observer on parsed lines, not in `parse_line`: changing base kinds would move `golden/expected/`, which this round must not edit. Its fixture is `golden/rust-fixtures/stability.log` (placeholders), kept out of `golden/fixtures/` because the golden test reads every file there.
  - Only `hostType="Replicant"` lines count; `GameClient` lines are the client's echo of the same event. Teardown (30010) and shutdown (30020) are routine and left out of the disconnect count but kept in the category breakdown.
  - Own SQLite file (`stability.db` in the app data folder), not gc-store: gc-store refuses a schema it does not know, so a new table there would lock older builds out of the history. Sessions are keyed by the `Log started` line, never the path, so the live log and its later backup are one session; which session each file is in is kept by a hash of the file key, so a resumed mid-file read lands in the right session. A replay adds nothing twice (rows keyed by content).
  - Never reading the archive twice: on a new install the core's first backfill feeds the observer; on an install whose core already has a history, the store owes one replay, which the tab asks the core for once (`Action::Replay("stability")`); after it the store is marked covered and is fed by the normal incremental read.
  - Labels: sessions, verified crashes (cause 30013), disconnects and categories are verified (counted from explicit lines); inferred crashes (a finished session with no disconnect line before its log ended), average session length (first to last line) and ship hours are inferred. The live log's current session is not judged until the game starts a new log.
  - Screen: a Stability tab in gc-screens-local at order 18 (after Ledger), with Session health and Ship usage views; no gc-server routes were added (not asked).
  - Cost: on a 256 MiB synthetic archive (gc-perf) the observer took 17 % of parse time at first, mostly one write per batch for repeated ship releases; after writing ship hours only when new, about 2 % (ignored test `gc-stability/tests/cost.rs`, release build, measured on a shared machine).

## Cleanup round 1 (2026-12-04): library updates and WiX 6

- O1, rusqlite update (2026-12-04):
  - `rusqlite` 0.37 to 0.43 (newest on crates.io; needs Rust 1.89, builds on the pinned 1.100.1) in gc-store and gc-stability, `bundled` kept. `libsqlite3-sys` 0.35 to 0.40, bundled SQLite 3.50.2 to 3.54.1, which fixes RUSTSEC-2026-0459 (stale memory with a mismatched `-wal` file). Verified by `gc-store/tests/sqlite_version.rs` (failed with 3.50.2 before the update).
  - No code or schema changes were needed; all store, golden, idempotency, import, crash and stability tests pass unchanged (verified). The lock change was limited to `cargo update -p rusqlite -p libsqlite3-sys`: it also moved `hashlink` 0.10 to 0.12, dropped `hashbrown` 0.15 and `foldhash` 0.1 (one fewer duplicate), and added `sqlite-wasm-rs` and `rsqlite-vfs`, which rusqlite pulls only for wasm targets, so they are not built here (verified in rusqlite 0.43's manifest).
  - Speed: the stability observer still costs 2.3 % of parse time on the 256 MiB synthetic archive (`gc-stability/tests/cost.rs`, release, shared machine), about the 2 % recorded in round 5 (verified).
- egui family 0.36 to 0.38 (plan item O2, branch opt1/ui, 2026-12-04):
  - egui, eframe and egui_kittest go to 0.38.0, the newest on crates.io; it builds on the pinned Rust 1.100.1 (egui asks for 1.95). Cargo.lock changes only in the egui family and what it pulls (accesskit 0.25, kittest 0.5, skrifa, vello, arboard's Wayland backend `wl-clipboard-rs`).
  - Deprecations moved, not silenced: `Id::new` to `Id::unique` (same hash, so stored widget state keeps its ids), `WidgetType` to `Role` (`TextEdit` to `TextInput`, `Other` to `Unknown`), `ColorImage::size` and `pixels` to `resolution()` and `pixels()`, `TextureHandle::size_vec2` to `resolution_vec2`, `TextEdit::vertical_align` to `align`, `Visuals::striped` to `grid.striped` and `table.striped` (both off, as before), `code_bg_color` to `code.bg_color`, scroll `offset` to `clamped_offset()`, and the new `MouseWheel::source` in a test.
  - Features egui 0.37 made opt-in, turned back on: eframe `clipboard` (without it copy and paste silently stop; gc-app `eframe_is_built_with_the_clipboard` failed first) and egui `default_fonts` plus `monochrome_emoji_fonts` (egui's emoji fonts, our symbol fallback). eframe's new `system_fonts` (scans the computer's fonts at start) is left off: the bundled fonts keep the look the same everywhere.
  - Look kept: egui 0.37 gave text fields the button padding and the 34 px control height. gc-ui-kit's theme now registers a text field style with the old 4 by 2 px padding and no minimum height (egui's `experimental` feature, which only makes the theme types nameable). Verified: gc-ui-kit `single_line_text_fields_keep_their_compact_size` failed first, and the gallery screenshots made with egui 0.36 match 0.38 within kittest's default threshold; the overlay (14b to 14d) and Stability (27, 27b) pictures match unchanged.
  - Changed, small: the voice settings device boxes (15c to 15f) draw their text about one pixel to the left (egui builds combo boxes from atoms now); regenerated with `UPDATE_SNAPSHOTS=1 cargo test -p gc-screens-voice --features snapshots`.
  - Changed, a fix: kittest now fails a test on a character no font can draw. Four were drawn as empty boxes before (inferred: the font set is the same as in 0.36): `₿` in contract pills, `▸` in a settings question, `✕` on Home filter chips and `⤺` in the feed's mission counts. Inter and Hack are now the last fallbacks in every family (only glyphs that drew nothing change), and `✕` became `×` and `⤺` became `↩`, which the bundled fonts have. Verified by gc-ui-kit `screen_symbols_have_a_glyph_in_every_family` (failed first) and the screen tests that panicked.
  - Not changed: the unmaintained `zvariant`, `zvariant_derive` and `zbus_names` (RUSTSEC-2026-0370 to 0372) stay. `cargo tree -i zvariant` before and after: zvariant 5.15.1 via accesskit_unix (0.21.1 before, 0.24.1 after, the newest) and zbus 5.19. Leaving it needs an accesskit_unix release on zbus 6.
  - Overlay, idle and tests: the debug app under a virtual X display (Xvfb, Mesa software GL) opened the main window and the overlay as a second native window, logged no warning, and used 0 to 1 CPU ticks (of 100 per second) over 20 idle seconds (verified, run by hand, not a test). The perf harness was not run: its measurement mode opens no window, so egui is not in its path. One full run hit a race in gc-app `every_app_tab_names_its_controls` (a tab's background read woke the harness after `run`'s four steps; passed 6 of 6 reruns); the test now retries `run_ok` a few times. 919 tests pass (verified, Linux), plus the four `--features snapshots` picture tests.

## Star Citizen 5.0, round U1 (2026-12-18): Game.log re-check

- Where new line readings live (2026-12-18): `gc_parse::current`, not the
  rule table in `gc_parse::parse_line`. The table is the port of the JS
  parser: the golden files and the upstream sync's `golden_dump`
  comparison check it, and a rule the JS lacks would show as a false
  difference on the next sync. `current::read` runs only on a line the
  port left as `log:notice`; `gc_parse::parse_line_current` (port, then
  `current`) is what gc-core's engine, worker and reparse call, so every
  observer sees the new kinds. `gc_parse::rules()` (the `/rules` route)
  and the golden output are unchanged (verified by gc-parse
  `the_port_itself_is_unchanged` and the golden test). Same reasoning as
  `gc_parse::stability` in round 5. Each reading carries `verifiedOn`.
- Ship destroyed (2026-12-18): `<Vehicle Destroyed>` is read as
  `vehicle:destroy` with the old rule's field names (`vehicle`, `cause`,
  `attacker`, `fromLevel`, `toLevel`, `damageType`) plus `vehicleClass`,
  `ownerId`, `driverId`, `reason`, `killer`. Verified on 4.10: all 1,300
  lines in Neo's 4.10.0 logs (builds 13165946 and 13220821) match; none in
  his 5.0 logs yet, so unverified on 5.0. The line has no zone, no
  position and no owner or driver name, and `driver` is `[0]` on all but
  one line, so "my ship" means the owner id equals my GEID. The old
  `<Vehicle Destruction>` rule stays for old logs.
  - Where it feeds: the monitor's vehicle list and the live feed ("X
    destroyed (Combat) by Y"), the flagged list, and Deaths. The Ledger
    never read ship losses (it is a money ledger), so nothing changes
    there. The planned last-ship-location item has no consumer yet.
  - Zone and position: the feed never showed them; Deaths used the zone
    only as a fallback for the place in the headline, so a death whose
    only place source is this line reads "an unknown location". Position
    was never used outside the parser.
  - Deaths: in Neo's 4.10 logs 41 of his own ships were destroyed; 16 came
    2 to 30 s before his corpse line, 25 with no death (parked or left
    ships, inferred). So the current line never opens a death incident: it
    joins an open one, or one that opens within 60 s after it. Its
    `reason` decides the cause: only `Combat` with a named killer is
    "Ship destroyed"; `SelfDestruct` names the ship itself as killer and
    is not combat. Tests: gc-insights `my_ship_lost_*`, gc-core
    `the_current_vehicle_destroyed_line_is_a_ship_loss`.

## Fabric fixes (2026-12-21, Neo: "Start the fixes")

- No JavaScript was changed; every fix uses a route or file the sidecar
  already had. Tests use a fake sidecar, so the routes and the history file
  were also checked once against the real one (Fabric off, temp folder).
- Offline Mode: the app's own switch decides. It is applied when the sidecar
  starts and on each change. If it is on and cannot be applied, an unlock
  fails, because unlocking is what starts the peer network. Update checks and
  game data downloads are not Fabric and keep working; Settings says so.
- History hand-over overwrites the sidecar's file, so rows merged from peers
  last only until the next start, as before.
- Feed asks for `/feed` every 10 s, only on screen and only when widened. The
  sidecar's copies of local log lines are dropped: gc-core has them.
- Discord: saving a token starts the bot at once (sidecar behaviour), so the
  page says so and shows what it posts. Secrets are never read back.

## Telemetry part 2 (2026-12-23, Neo: "Rest of telemetry", all local)

- Derived moments leave the reader through a sink on its own thread, not
  through the window: egui draws no frames while minimised, which is when
  Neo plays. Only `gc-app/src/moment_links.rs` connects it to the stores.
- Now saved to disk: where each ship was left, and one row a minute of
  server health (30 days). The licence text says so. Neither has a server
  route, Fabric message or group view, and a test checks it.
- The log's guess of a ship's place is always marked inferred, with the age
  of the place name; the log never says where the ship itself is.
- Nyx I sector and settlement names are not fixed per id, so none is built in.
- Cargo: a contract title's destination names all its unnamed drop-offs (Neo:
  "Yes, use the title"). Shown only; a multi-stop title teaches no place name.

## Fabric parity round (2026-12-21, Neo: "Go as far as you can without me")

- What was built, left out and checked: `docs/fabric-parity.md`.
- Public keys have two forms: 66 hex (identity, groups, contracts, presence)
  and 64 hex (chat authors, note authors, wallets). Compare with `same_key`,
  never `==` (`gc-screens-social::chat_keys`, `gc-app::alerts`).
- Private groups: the sidecar's `/groups/:id` routes want a web session, which
  this app has not. After a 403, `group_data.rs` reads the same facts from the
  list, inbox and shared fleets, and every change sends `actor`.
- Pop-ups come only from `gc-app/src/alerts.rs`, on its own thread, so they
  work while the window is hidden. Screens raise none. A channel's first look
  is never announced, except a direct conversation that is new since the start.
- Opening a conversation from elsewhere: pref `chat.open`, then the Chat tab
  (`chat_open.rs`). Pick ids from `0xc4a7_0000` up belong to Chat.
- `fabric:` links: off by default. The switch writes the per-user Windows
  handler only if no other program holds it, and removes only our own. A link
  never acts by itself.
- Account switch: the key file's public fields change only after the shell
  reports the new key in use; the sealed secret is never rewritten.
- Received files: name cleaned, never overwritten, never opened, marked as
  coming from the internet.

## UI profiles (2026-12-22, Neo: "All four")

- Four looks, picked in Settings > Appearance: Clean (default, today's look),
  Flight Deck, Hologram and Bridge (Bridge has four accent colours). The pick
  is saved as `appearance.profile` (`clean`, `flight-deck`, `hologram`,
  `bridge`); an unknown name falls back to Clean.
- Colours are no longer constants. `theme::ink()` and the rest read a
  per-thread `Look` (palette, effects, motion). egui draws on one thread, so a
  thread-local is enough and needs no lock. Sizes (`CONTROL_H`, `ROW_H` and
  the rest) stay constants: every profile keeps the same layout, so a switch
  never moves a button.
- Clean is pinned to the old values by `clean_keeps_the_original_tokens`,
  with one change on purpose: `FAINT` went from about 3.5 to 1 contrast to
  about 4.5 to 1 (alpha 102 to 126), the readability fix left open in round 5.
- Shapes and glow come from `widgets::fx` (chamfered corners, glow, corner
  brackets, segmented meters). Screens call the same widgets as before; only
  `panel`, `stat`, `section_label`, buttons and the Cockpit meter changed.
- Motion (sweep line, star field, start-up sequence, blinking lamps) repaints
  about 30 times a second only while a moving profile is on screen and the
  window is in front. "Reduce motion" stops all of it; "Pause animation when
  GoonCitizen isn't the active window" is on by default.
- The in-game overlay keeps the Clean colours unless "Use the profile's
  colours in the in-game overlay" is ticked, because it sits over the game.
- New fonts, all SIL Open Font License, licence files beside them:
  Chakra Petch, IBM Plex Sans, IBM Plex Mono, Oxanium, Exo 2. Inter stays
  loaded as the last fallback in every profile.
- `gc-ui-kit` feature `soft-render`: a small CPU renderer for kittest so
  pictures can be made on a machine with no graphics card
  (`tests/soft_pictures.rs`, ignored by default). Test-only; the app does not
  use it.

## Disconnect safety net (2026-12-24, Neo: "Disconnect safety net")

- A record is made only from a live server-channel disconnect line that is
  not routine and not the player's own quit. Old lines (archive, backfill,
  replay) never make one, because the at-risk part is read from today's
  stores and would be wrong for an old disconnect.
- What was at risk is read once, at the line, from the app's own stores
  (Cargo board, ship places, where you are) through a capture function that
  gc-app passes in; gc-safety depends on none of those crates. The observer
  is added last so those stores already hold the batch.
- The checklist is general advice, labelled so on screen; it never claims to
  know what the game did with the ship or cargo.
- No desktop pop-up: the banner shows while the window is open, keeping the
  rule that pop-ups come only from `alerts.rs`.

## Cockpit action buttons (2026-12-27, Neo: "Build the buttons")

- This changes the rule that the app never acts in the game. It now may, when
  the player presses a button for that one action. Off by default.
- The game's own action service comes first: no key needed, and the game says
  whether it worked. A key press is the second route, behind its own switch.
- The route is picked before the press and never changed after a failure,
  because the first try may have worked and most actions are toggles.
- Default keys are not guessed. The game's file holds only changed keys, and
  the one public list found is partial and older than 5.0. The player sets the
  missing ones in Settings.
- The game's window is found by class and title. Its process is never opened.
- `gc-gamekeys` is its own crate, so the code that can press keys stays small
  and a source check can name it.

# HANDOFF: pick up here (any session, any machine)

*Last updated 2026-12-29. Update this file whenever you
stop work. Every hand-over must include it (Neo's rule, 2026-12-19).*

## 1. Read these first, in this order

1. **This file**: where work stands right now and what is in flight.
2. [`rust/BRIEF.md`](rust/BRIEF.md): plain-English picture of the app, for Neo
   and newcomers.
3. [`rust/PICKUP.md`](rust/PICKUP.md): the agents' guide. **Its rules section is
   binding**: never push upstream, publish nothing without Neo's yes, no personal
   game data in commits, label verified versus inferred.
4. [`rust/DECISIONS.md`](rust/DECISIONS.md) before changing anything shared.
5. [`rust/docs/collab/`](rust/docs/collab/README.md): the rules for handing
   work between agents, the checked state, and the open decisions.

The root `AGENTS.md` and `CLAUDE.md` describe the **older Node app** on
`master`, not this branch. For the Rust app, `rust/AGENTS.md` and
`rust/CLAUDE.md` apply.

## 2. Where the work is

| What | Where |
|---|---|
| Rust app (the active product) | branch `rust-rebuild` of `Neorion/star-citizen-live`, folder `rust/` |
| Older Node app | branch `master`; open pull request #21 (`feature/ledger` → `master`), waiting on Neo |
| Map ideas source | separate repo `Neorion/Verseview` (VERSEMAP), read-only for this work |
| Public test download | GitHub pre-release `rust-v0.1.0-pre.20261219` (unsigned MSI, built from `0dda6a1`) |
| Windows app builds | GitHub Actions workflow `rust` on every push: artifact `gc-app-windows-x64-<sha>` (single exe) and `GoonCitizen-rs-msi-<sha>` (installer). Artifacts expire; they are not releases |

Agent worktree branches `claude/load-planner-*`, `claude/travel-times-*` and
`claude/u1-log-50-*` have **no work left that is not on `rust-rebuild`**
(checked 2026-12-19).

## 3. State as of 2026-12-26

Short on purpose. Checked facts, with how each was checked, are in
[`rust/docs/collab/STATE.md`](rust/docs/collab/STATE.md).

**Who owns what** (one owner per job; add your name before you start)

| Job | Owner | State |
|---|---|---|
| Code review of the Rust app at `5b4fa7f` | Grok Build | Brief: `rust/docs/review-2026-12-26/HANDOFF-grok-build.md`. No findings on GitHub yet |
| One-screen Cockpit (`cockpit.rs`, `cockpit_ship.rs`) | Claude Code | Done 2026-12-27, in the test app. Design: `rust/docs/cockpit-one-screen.md` |
| Shared notes for all agents | Claude Code | Done 2026-12-26: `rust/docs/collab/` and `rust/docs/inbox/` |

- **Newest, 2026-12-29: the On Foot page rebuilt** (Neo: "Start step 1", after
  naming Spooner's On Foot, Flight and Map screens "the standard of quality you
  need to aim for"). Neo saw the pictures and said "Push and
  install" on 2026-12-30: pushed (code: `b926417`), and in the test app since
  2026-12-30 as build `8a39525`. Steps 2 (Flight) and 3 (Map) are not approved yet;
  see "Quality bar" in `rust/docs/cockpit-parity-plan.md`.
  - New look: near-black panels, a narrow font (the Archivo already in the
    repo), our own icons, ten tiles for body and surroundings, gear boxes beside
    the figure, health ring and heart line, status, event log, contract card
    and your ships. None of Spooner's code, art or styling is used.
  - Code: `gc-app/src/cockpit_look.rs` (the drawing kit), `cockpit_foot.rs`
    (the page), `gc-telemetry/src/events.rs` (event log, memory only),
    `figure3d.rs` and `figure3d/*.frag` (light and fine detail),
    `rust/tools/figure/make_figure.py` (new model; the file grew from 6.8 to
    9.8 MB).
  - **It grows with the window** (Neo: "Yes, grow with window"): text, icons,
    panels and gaps share one factor, set by the tighter side of the window
    (designed at 1216 x 700, never smaller than that, in steps of 5 %). Sizes
    go through `px()` in `cockpit_look.rs`. Flight and the rest do not grow yet.
  - The heart line is drawn from the heart rate; the game sends no trace. The
    calm, raised and high limits (100 and 140) are ours.
  - `TelemetryHub::fixed` shows made-up readings, for pictures and tests only.
    `boundaries.rs` fails if the app itself uses it.
  - Pictures: `cargo run -p gc-app --example foot_pictures -- <folder>`;
    `ONLY=live,off` takes just those.
  - Checks on Neo's PC, with the game running: format and lint pass, and all
    tests pass except `perf_mode_writes_a_report_without_a_window` (always fails
    here). Two voice tests in `mesh.rs` and one server test each failed once
    under load that day, and passed in the full run on the final code.
  - **Not verified:** live readings from the game, and memory use.
- **Earlier the same day: the first On Foot page** (Neo: "Build On Foot page"), package 1
  of `rust/docs/cockpit-parity-plan.md`. Pushed on 2026-12-29 at Neo's word
  (code: `7b983c4`); GitHub's checks passed on `a3a45b2` (run 52637927949); never installed, the rebuild above replaces it, see
  "Windows test app" below. **Don't use `daaa132`**: its lint failed on Linux
  (the picture tool's `image` library was Windows only); the next commit fixes
  that. A 3D armoured figure of our own
  that you can turn and zoom, showing what `Game.log` says is worn and carried,
  beside vitals, surroundings and the tracked contract.
  - Code: `gc-insights/src/gear.rs` (what is worn, saved in
    `insights/gear.json`), `gc-app/src/figure3d.rs` (3D view, needs OpenGL
    3.3), `gc-app/src/cockpit_foot.rs` (the page), `rust/tools/figure/` (makes
    the model `assets/figure.bin`; no game artwork in it).
  - Verified: pictures from a real window (`cargo run -p gc-app --example
    foot_pictures -- <folder>`), including turning and pointing at a piece; the
    gear matched the newest list in a real log.
  - **The main menu's character has its own gear in the same log lines.** It is
    told apart by `gamerules="SC_Frontend"`. On 121 real logs no torso armour
    was listed in the menu, and 225 menu outfits were.
  - **Not verified:** the page with live telemetry, and by Neo in the game.
  - Checks on the final code, Neo's PC: format, lint and all tests pass except
    `perf_mode_writes_a_report_without_a_window`, which failed here before too.
  - **Memory:** the figure adds about 30 MB in use, and 130 MB reserved
    (debug build, small test window, two runs). The whole app was not measured;
    it was already over the 150 MB target.
  - The boundary test now lists `cockpit_foot.rs` as part of the Cockpit tab and
    fails if that page uses files, the network or sharing.
  - Known limits: dropped, sold or used items stay listed until the next spawn;
    one figure shape for all armour makers.
- **2026-12-27: Cockpit on one screen**, at Neo's request. Tested with
  made-up data. **Seen on 2026-12-27 in the running app with live telemetry**
  (landed, in a ship): it works, with four faults. Neo finds it "still very
  basic". Next step is a proposal waiting for Neo:
  `rust/docs/cockpit-parity-plan.md`. All GitHub checks passed on `8ef72c1` (run
  52108061253, second try: one voice test lost 1 of 20 packets on Windows the
  first time, in code this change does not touch).
  **Neo's decision, 2026-12-27:** the app may act in the game when the player
  starts the action; this replaces "never presses anything". **Built the same
  day, off by default, never tried in the game:** 13 Cockpit buttons that use
  the game's action service, or press the player's key if they allow it. Code:
  `cockpit_actions.rs`, `gc-telemetry/src/actions.rs`, `gc-gamekeys`. Rules and
  the live checks still to do: `rust/docs/cockpit-actions-plan.md`.
  Grok Build: it is newer than the build you are reviewing. Report:
  `rust/docs/inbox/2026-12-27-claude-cockpit.md`. **Do not use `1a6cf5f`**: it
  failed the telemetry boundary test; the next commit fixes it.
- **Code before that:** the last code change was `4a6fa19`; everything between
  is documents. All GitHub checks passed on `5bf7b83` (run 52039917475).
- **Windows test app:** holds build **`8a39525`** since 2026-12-30 (verified:
  same file as the GitHub build; it starts, its window responds and it shows
  the unlock screen). All GitHub checks passed on it (run 52723106870). No agent
  has looked at the On Foot page in this installed copy yet. The Cockpit action buttons are off
  there until Neo turns them on, and nobody has tried them in the game. The one
  before it is kept as `app/gc-app.0d016f9.exe`. Hologram look; Cockpit alert
  sounds off, at Neo's request.
- **Telemetry, the one current answer:**
  - **Connection: yes, on 2026-12-24.** First on build `bc16443`, then on
    `5b4fa7f` after the swap and after one more restart (verified: a local
    link to the game on 127.0.0.1:2942). It is not connected now, because the
    game and the app are closed.
  - **Values on screen: no agent has read them**, neither the Settings preview
    nor Cockpit. Whether they are right is unknown.
  - The passphrase is in Windows Credential Manager. The support and privacy
    contact is still not set, so no public build may include telemetry yet.
- **Memory:** 281 MB on Neo's PC, on **`bc16443`** with telemetry on, against a
  150 MB target. Cause not known. **The current test build has not been
  measured there.** GitHub's tests, telemetry off, show 58 to 73 MB on Windows.
- **Not yet seen on screen by an agent:** the four looks, the safety net,
  server health, Cargo "You are here", and Cockpit with live values.
- **Upstream moved (new):** `feature/passport` went from our base `dfbe14d` to
  `5907e95` on 2026-12-21 and can now share telemetry with other players. Our
  rule is that telemetry stays on this PC. **Do not sync** until Neo decides.
- **Name:** Neo calls the server boundary idea **Tripwire** (2026-12-29):
  knowing when you cross between game servers, and which server covers which
  area. Groundwork: `gc-insights/src/shards/`. Its handoff lines are inferred
  evidence, not proof of a boundary.
- **Decisions waiting on Neo:** [`OPEN.md`](rust/docs/collab/OPEN.md).
  **Older documents that are out of date:**
  [`DOC-DRIFT.md`](rust/docs/collab/DOC-DRIFT.md). History of each round:
  `rust/PICKUP.md`.

## 4. In flight / next (each needs Neo's go unless marked)

1. **Better Map** (Neo, 2026-12-19: "the experience is very lacking"). The ideas
   list is in `rust/BRIEF.md`, "Proposed next: a better Map". **Not started:
   Neo picks which ones.** Known flaw: the Map tab is `ScreenClass::Sidecar`, so
   it is hidden when the sidecar is off, even for its log-only parts.
2. **One 5.0 contract screenshot** from Neo, for the screenshot reader.
3. **U2/U3 telemetry**: Neo accepted CIG's Developer Terms on 2026-12-20 (UTC)
   and Eric confirmed nothing in the app is paid. U2, the read-only reader
   (`gc-telemetry`, Settings > Game telemetry), is built; see "U2 results" in
   `rust/PICKUP.md`. U3 parts 1 and 2 are built. Neo turned it on
   and it connected (2026-12-24). **Next: someone reads Cockpit during a live
   flight**, with Neo's go, and checks PICKUP's "Not verified" list. Building needs `protoc` on PATH (installed on
   Neo's PC 2026-12-22). A release with the reader also needs a support and
   privacy contact. Left of U3: cleaner travel times, T6, T7.
4. **Publishing:** on 2026-12-19, Neo said "Publish pre-release". The first public
   **pre-release** is `rust-v0.1.0-pre.20261219`: the unsigned MSI from commit
   `0dda6a1` plus `SHA256SUMS.txt`. Still open: the signing key, the real version
   numbers, and whether the updater ever reads Releases. Each **new** release or
   tag still needs Neo's explicit yes.

## 5. Running the test app on Neo's Windows PC

Neo tests a GitHub-built exe, not a local build. The layout, relative to the
projects folder:

```
rust-rebuild-run/
  start-gooncitizen-rs.cmd   starts the app at Idle priority, data in .\data
  app/gc-app.exe             current test build (gc-app.old.exe = previous)
  app-new/<sha>/             downloaded builds
  data/                      the app's own data (never commit it)
```

To update it: download the `gc-app-windows-x64-<sha>` artifact with
`gh run download <run-id> -n <artifact> -D app-new/<sha>`. Stop the running
`gc-app` and its sidecar `node`. Copy the current exe to `gc-app.old.exe`,
copy the new one in, update the commit in the start script's comment, then run
the script.

The start script sets `GC_DATA_DIR`, `SC_FABRIC=0` (no peer network), and
`GC_SIDECAR_NODE` / `GC_SIDECAR_APP_DIR`, which point at the Node and JS files of
the copy installed on 2026-12-03 under `%LOCALAPPDATA%\Programs\GoonCitizen-rs`.
The JS was unchanged since then (checked 2026-12-19). Without those two
variables the sidecar can't start, and the Map and Missions tabs stay hidden.

**Limits on Neo's PC:** he plays while agents work. Build at Idle priority with
`cargo -j 2`, run tests for one crate at a time, and leave full builds to CI.
Check C: has at least 20 GB free first (it filled up on 2026-12-18). The game
install and its logs are read-only. Never write there.

## 6. Moving to another machine

- `git fetch origin && git switch rust-rebuild && git pull --ff-only`.
- macOS notes are in PICKUP, "Set up on macOS". Never regenerate the golden
  files on a Mac.
- Personal data (Game.log files, screenshots, the app's `data/` folder) is not
  in the repo and must not be. Ask Neo for sample logs if you need real lines,
  and keep them out of commits.

## 7. Before you stop

Update section 3 and section 4 above, plus PICKUP's tables. Commit with the
co-author line, and push to `origin rust-rebuild` (fetch, rebase, then
`git push origin HEAD:rust-rebuild`, never force).

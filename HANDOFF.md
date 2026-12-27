# HANDOFF: pick up here (any session, any machine)

*Last updated 2026-12-26. Update this file whenever you
stop work. Every hand-over must include it (Neo's rule, 2026-12-19).*

## 1. Read these first, in this order

1. **This file**: where work stands right now and what is in flight.
2. [`rust/BRIEF.md`](rust/BRIEF.md): plain-English picture of the app, for Neo
   and newcomers.
3. [`rust/PICKUP.md`](rust/PICKUP.md): the agents' guide. **Its rules section is
   binding**: never push upstream, publish nothing without Neo's yes, no personal
   game data in commits, label verified versus inferred.
4. [`rust/DECISIONS.md`](rust/DECISIONS.md) before changing anything shared.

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

- **Outside review by Grok Build (Neo, 2026-12-26): handed over, no findings
  yet.** The brief is `rust/docs/review-2026-12-26/HANDOFF-grok-build.md`;
  findings go next to it. Nothing in them is to be built without Neo's yes.
- **Memory over target with telemetry on (open):** 281 MB on Neo's PC
  (`bc16443`, 2026-12-24) against the 150 MB target in `rust/PLAN.md`. Cause
  not known; Grok is asked to look.
- **Ship visuals (Neo, 2026-12-24: too basic, wants detailed models): waiting
  on a decision.** RSI's artwork needs its written permission under the SDK
  licence. Options are in section 7 of that brief. Nothing built.
- **Cockpit alert sounds are off in Neo's test app** at Neo's request
  (2026-12-24, its own setting; the default in the code is still on).
- **Test app on Neo's PC now runs `5b4fa7f`** (the roll-up of everything on
  `rust-rebuild`; GitHub run 51568828495, all jobs passed). It reconnected to
  the game's telemetry by itself after the swap (verified: link to
  127.0.0.1:2942). The previous build is kept as `app\gc-app.bc16443.exe`.
  Old JavaScript branches (`feature/*`, `feat/*`) were reviewed and not
  merged: they belong to the Node app, and the Rust app already has most of
  their features; "op participation" is the one not rebuilt.
- **Telemetry reader on the live game (2026-12-24): connected.** Neo turned on
  Settings > Game telemetry in the test app (build `bc16443`, which has the
  U2 reader but not U3's Cockpit, ship and health features) while playing.
  Verified from outside the app: a steady TCP link from the app to the game
  on 127.0.0.1:2942, held over several checks without reconnecting; the
  setting saved as on, port 2942; the passphrase in Windows Credential
  Manager. The app used 0.4 to 0.5 % of one core and 281 MB while
  connected. Neo said it "seems to have worked"; **what the stream carries
  was not read by an agent**, so PICKUP's "Not verified" lists for U2 and U3
  still stand, apart from "never connected". Next: put a U3 build in the
  test app and look at Cockpit with the game running.
- **Saving the passphrase failed at first** with "Platform secure storage
  failure: Windows error code 8". Windows Credential Manager refused every
  new entry, not only ours (a plain test write failed the same way). It held
  about 290 entries, 248 of them Xbox sign-in tokens. With Neo's yes, all
  but the 10 newest Xbox tokens were removed, and saving worked. Likely
  cause (inferred): the store was full. Other players can hit this; the
  Settings text could say so, and a "this session only" fallback would let
  the reader work anyway (not built).
- **UI profiles (Neo: "All four"): built.** Clean (default), Flight Deck,
  Hologram and Bridge, switched live in Settings > Appearance, with Reduce
  motion and a pause while the window is not in front. Tests and clippy pass
  on Linux; not yet seen on Windows or timed on SNOWFLAKE. Details: PICKUP,
  "UI profiles round"; design choices: DECISIONS, "UI profiles".
- **Telemetry round U3, part 2 (Neo: "Rest of telemetry"): built.** Where you
  left your ships, server health in Stability, "You are here" in Cargo,
  tracked contract on the overlay. Details and what is not verified: PICKUP,
  "U3 results, part 2". Tested against CIG's mock server only; the feed has
  never run against the live game. The game was seen listening on port 2942
  on 2026-12-23, so its telemetry option is on. The log-based ship list was
  seen working on his live game the same day (telemetry off).
- **Cargo stop names:** the contract title's destination now names every
  drop-off the log does not name, on all Cargo cards (Neo, 2026-12-23).
- **App check (2026-12-22, build `57c44f5`, real logs):** Home, Cockpit,
  Deaths, Stability, Map, Cargo and Game contracts looked at. Fixed: route
  cards overlapping their buttons, bare numbers in the Map's recent list,
  wrong Nyx I names from U1. Not looked at: Ledger, Fleets, Mining, Network,
  Quiet servers, Settings.
- **5.0 cargo and ship-destroyed lines: verified** on 18 logs (PICKUP, U1).

- **Fabric parity round (2026-12-21, Neo: "Go as far as you can without me"):
  built.** Chat, groups, people, presence, account switch, network, Discord,
  pop-ups and `fabric:` links. `rust/docs/fabric-parity.md` says what is in,
  what is left and why. Automated tests pass and the routes were checked on
  the real sidecar with the peer network off. The main new screens were
  looked at as pictures drawn from test data, which found two layout bugs
  (fixed). **Not yet done:** a look in the running app, a real Windows pop-up
  or `fabric:` link, and a try with two real peers and Discord.
- **Fabric review and first fixes (2026-12-21, Neo: "Start the fixes"): done.**
  `rust/docs/fabric-parity.md` lists what the original app has and Rust does
  not, and the six fixes: Offline Mode, peers' events in Feed, shared history,
  Discord bot setup, wallet amounts, starting mid-game. The sidecar routes were
  checked against the real JS sidecar with the peer network off; not tried with
  real peers, Discord or a wallet.
- **Contracts tabs (2026-12-21, Neo: "Build both"): done.** Game contracts has
  the Cargo board's Resync, clears and quiet-log warning. The player Contracts
  tab hides in-game contracts unless "From log" is ticked. Tests pass for
  `gc-cargo` and `gc-screens-social`; not yet seen in the running app. The
  copy installed on 2026-12-03 and the pre-release do not have this.
- **Star Citizen 5.0 round U1: done** (commits `03766d8` to `92c65ad`, follow-up
  `0dda6a1`). Rule checker, new ship-destroyed line, "Where you are" on Home and
  Map, Nyx I names, five new ships. Details: PICKUP, "U1 results".
- **CI:** all jobs passed on `92c65ad` after one rerun. The Windows speed check
  failed once at 3.6 s on a slow runner, then passed at 0.4 s. On `0dda6a1`, the
  tests and the Windows exe passed; check the speed and MSI jobs.

## 4. In flight / next (each needs Neo's go unless marked)

1. **Better Map** (Neo, 2026-12-19: "the experience is very lacking"). The ideas
   list is in `rust/BRIEF.md`, "Proposed next: a better Map". **Not started:
   Neo picks which ones.** Known flaw: the Map tab is `ScreenClass::Sidecar`, so
   it is hidden when the sidecar is off, even for its log-only parts.
2. **One 5.0 contract screenshot** from Neo, for the screenshot reader.
3. **U2/U3 telemetry**: Neo accepted CIG's Developer Terms on 2026-12-20 (UTC)
   and Eric confirmed nothing in the app is paid. U2, the read-only reader
   (`gc-telemetry`, Settings > Game telemetry), is built; see "U2 results" in
   `rust/PICKUP.md`. U3 parts 1 and 2 are built. **Next: Neo turns it on**
   (Settings > Game telemetry, passphrase from the game) and flies; then check
   PICKUP's "Not verified" list. Building needs `protoc` on PATH (installed on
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

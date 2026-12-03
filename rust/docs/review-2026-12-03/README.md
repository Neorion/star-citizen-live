# Review of the Rust rebuild, 2026-12-03: findings, options, decisions

Three independent reviewers each read one part of the Rust app on
`rust-rebuild` at commit `9bd3225`, before the `feature/passport` sync. A
fourth reviewed the feature backlog on the fork's other branches. None of them
saw the others' conclusions. The lead agent then re-checked the top findings
in the code. The detailed reports are next to this file:

| Report | Covers |
|---|---|
| [`data-path.md`](data-path.md) | Log reading, parser, history store, event bus, deaths, ledger, speed test |
| [`security.md`](security.md) | Local web server, sidecar bridge, updater, installer, CI (continuous integration), project rules |
| [`screens-and-decisions.md`](screens-and-decisions.md) | App shell and screens, parity with the Electron app, options for the open decisions |
| [`branch-backlog.md`](branch-backlog.md) | The 28 other branches: what each holds, what is worth porting, what can be archived |

Labels: **verified** means a reviewer ran something (a test or a probe) that
showed it. **Inferred** means read from the code, not run. Sizes are
estimates: S = under a day, M = one to three days, L = about a week, for one
agent.

## The short version

- **The rebuild is in good shape.** No critical issue was found anywhere.
  Slow work stays off the window's thread, the window does not redraw when
  idle, the updater refuses every update until a real key exists, and no
  personal game data, secrets or keys are in the branch's 98 commits
  (verified).
- **Two high findings, both small to fix:** history can be lost if the app is
  closed while it finishes reading a log the game has just moved into
  `logbackups`; and one missed sidecar health check throws the player off
  the screen they are on.
- **Five medium findings,** about a week of work in total: two about trusting
  local programs too much, one about double counting after a crash, one about
  sessions saved under the pilot "unknown", and three small screen
  behaviours.
- **The biggest gaps against Electron** are group voice and push-to-talk, the
  group overlay, the system tray, and the identity auto-lock after idle.
- **Backlog:** four of the fork's feature branches are already ported to Rust.
  Stability and crash tracking per game build is the best next feature.

## Findings, ranked across all reports

| # | Severity | What goes wrong, in plain words | Evidence | Recommended fix | Size |
|---|---|---|---|---|---|
| 1 | High | If the app is closed (or a database write fails) while it reads a log the game just moved into `logbackups`, it still marks that log as fully read. The rest of that session is never saved. A test kept 58 to 158 of 2,408 lines. `gc-core/src/worker.rs:536-572` | Verified (test); lead re-read the code | Mark the log read only after a clean finish | S |
| 2 | High | One missed sidecar health check (5 s) hides every Fabric tab and moves the player to Home, closing their page; they stay on Home when the sidecar answers again. Most likely on a slow PC. `gc-app/src/runtime.rs:530`, `shell.rs:455, 887` | Verified (test); lead re-read the code | Count the sidecar down only after 2 to 3 misses, and return the player to their tab | S |
| 3 | Medium | The sidecar bridge trusts whatever answers on the sidecar's port. A program that grabs the port while the sidecar restarts receives the per-launch token and, automatically, the identity's private key. `gc-bridge/src/sidecar.rs:286-478` | Verified (probe) | Start Node on port 0 and read the real port from its own output; new port on each restart | S |
| 4 | Medium | The local web server blocks 8 sensitive sidecar routes and forwards everything else. On `feature/rsi` that exposed the Android-only device-link approval and identity cross-sign to other local programs. Passport removes both routes upstream; its new routes are being checked in the sync (see below). `gc-server/src/proxy.rs:21-38` | Verified (forwarding); inferred (signing) | Block risky routes now; then switch to an allowlist of the routes the app uses | S, then M |
| 5 | Medium | The list of moved logs already read lives in `live-log.json`, outside the database. If it is lost, or the app is killed at the wrong moment, logs are read again and the heatmap and session counts go up twice | Verified (test) | Keep that list in SQLite, saved with the rows | M |
| 6 | Medium | When the app is already running as the game starts (the usual case), the session is saved before the login line and recorded as pilot "unknown", which skews per-pilot figures | Verified (test) | Save the live log's session row when the file is finished | S |
| 7 | Medium | The notifications bell, broadcast banner, Peers, Messages, Wallet, presence and Files stop refreshing while nobody touches the window (Chat is fine). `gc-screen` `Poller` | Verified (test) | Let the poller schedule its own next redraw | S |
| 8 | Medium | The chat box loses the cursor after each Enter | Verified (test) | Give the box focus back after sending | S |
| 9 | Low | A crash inside the deaths, shards or ledger module would silently stop all history saving (a fuzz run of 38,000 garbled lines found no such crash) | Inferred | Catch it per module, switch that module off, report it | S |
| 10 | Low | The "rotated log counted twice" fix covers only the followed log; other channels such as PTU can still double count | Inferred | Apply the same check to every channel | S |
| 11 | Low | The deaths journal and the ledger can lose their last entries in a crash | Inferred | Save at the end of each file and on live changes | S to M |
| 12 | Low | Importing the old Electron `history.json` never runs in a real install: it looks only in the Rust app's own folder | Inferred | Look in Electron's data folder too, once, with the player's ok | S |
| 13 | Low | Websites can make the browser send GET requests the server forwards to the sidecar (they cannot read the answers) | Verified (forwarding) | Refuse cross-site requests on every method except page loads | S |
| 14 | Low | The weekly upstream-drift check has never run: GitHub runs schedules only from the default branch, `master`, which has no workflows | Verified (GitHub API, read-only) | Needs Neo: put that one workflow on `master` (without saving a build cache), or run it by hand | S |
| 15 | Low | CI actions are pinned by tag, not by exact commit | Inferred | Pin by commit, with the tag in a comment | S |
| 16 | Low | If the installed app folder is missing, the app searches parent folders and could run a planted `scripts/node.js` from the drive root | Inferred | In an installed build, accept only the app's own folder | S |
| 17 | Low | Smaller screen issues: the overlay can forget a moved position; a new log path needs an unexplained restart; keyboard and screen-reader gaps; a stale answer can show briefly after a filter change; two large uploads can stall sidecar screens | Mixed, see report | See `screens-and-decisions.md` | S each |

### Fix round status (2026-12-03)

Neo chose option A. Findings 1 to 8 are fixed and merged into
`rust-rebuild` at `3f1bc27`. Each fix has a test that failed before it
(verified). CI run 47037113073 passed every job on Windows, Linux and
macOS, including the MSI install and self-check and the 4 GiB speed test
(verified).

| # | Status | Still inferred |
|---|---|---|
| 1 | Fixed; a second loss found and fixed too (up to 64 KiB skipped after a stop between batches) | None |
| 2 | Fixed: 3 misses in a row before "down"; player returned to their tab and page | Behaviour on the slow PC itself |
| 3 | Fixed: port 0, port read from the child's own output, new port per restart; the installed sidecar answered healthy on Windows CI | None |
| 4 | Fixed: risky routes blocked, then a 116-pattern allowlist | What the web dashboard loses (listed in `PICKUP.md`) |
| 5 | Fixed: kept in SQLite, schema version 2 | An older build refuses the new database |
| 6 | Fixed | None |
| 7 | Fixed: pollers schedule their own redraw | Idle CPU with a real window |
| 8 | Fixed | None |

Findings 9 to 17 are open. Finding 14 needs a change to `master`, which is
Neo's call.

### Options for the fixes

| Option | What it means | Trade-off |
|---|---|---|
| **A. Fix 1 to 8 now** (recommended) | One focused round after the Passport sync lands | About 7 to 9 working days for one agent, less in parallel. Removes every verified problem before anyone tests on a real PC |
| B. Fix only the two highs | 1 and 2 now, the rest later | About 2 days. Leaves the key-handling and double-counting issues open |
| C. Fix everything, lows included | A plus 9 to 17 | About 3 weeks. Lows 14 needs Neo's ok (a change to `master`) |

Recommendation: **A**, then the lows alongside feature work. Fix 2 before
the slow-PC measurement (decision 2 below), because a slow PC is where it
shows.

## Gaps against the Electron app

The full table (22 rows) is in `screens-and-decisions.md`. The ones a
player would notice:

| Gap | Matters | Options | Recommendation |
|---|---|---|---|
| Group voice and push-to-talk | High | (a) port voice natively, with a real global hotkey rather than Electron's keyboard polling (L+); (b) keep Electron for voice for now | (b) until the rest is settled, then (a) |
| In-game overlay shows your own stats, not your group (who is online, ship, location, voice) | High | (a) add a group view beside the current one (M); (b) replace it | (a) |
| No system tray: closing the window quits | Medium | Add a tray and hide-to-tray (M) | Do it with the overlay work |
| No identity auto-lock after idle | Medium | Port Electron's 30-minute default (S) | Do it with the fix round |
| Desktop notifications: one switch, no click-to-focus | Medium | Port the per-type switches (S to M) | Later |

## Open decisions

Decision 1 (sync to `feature/passport`) was taken on 2026-12-03: yes.
Full options for the rest are in `screens-and-decisions.md`.

| Decision | Options | Recommendation |
|---|---|---|
| 2. Measure on Neo's slow PC | A. run both measurement scripts there; B. trust the CI numbers; C. run only the Rust one | **A**, after fixing finding 2, and before decision 6 |
| 3. Look and feel | Overlay: keep about 45 % or default to Electron's about 22 % with the slider. Colours: keep or copy Electron's. Contract signing: keep the narrow route or a general one. Tabs: flat, grouped into about 5, or hideable | Default the overlay to Electron's look, keep the colours, keep the narrow signing route, group the tabs after Neo sees screenshot 02b |
| 4. Fabric package versions | A. ask Eric to tag the pinned commits; B. weekly "still fetchable" check; C. keep copies in a CI cache (needs Neo's ok under the no-copy rule); D. move to Fabric releases when they exist | **A plus B** now. Passport makes this more pressing: `package.json` now names branches (`feature/testnet5`, `feature/passport`); only the lock file pins exact commits |
| 5. Release key and where releases go | Key on Neo's PC with a USB backup; a GitHub secret; a GitHub secret behind his approval. Releases on the fork's GitHub Releases, or handed to testers | Key offline on Neo's PC with a USB backup; fork's GitHub Releases, only when he says |
| 6. Beside Electron or instead | A. beside, Rust Fabric off; B. beside, both on (different ports, same identity online twice); C. instead now; D. instead once voice, tray, group overlay and the slow-PC check are done. Inbound connections: dial out only; listen; dial out with an opt-in to listen | **A now, D later**; dial out by default with an opt-in to listen. Both apps default the Fabric peer to port 7777, so running both with Fabric on is likely to clash (inferred) |

## Feature backlog from the other branches

Full table and reasoning: `branch-backlog.md`.

- **Already in Rust (verified):** deaths, ledger, shard capture, mining
  calculator. Two small ledger follow-ups remain (keep item names; port the
  wiki place-name fallback).
- **Worth porting, in order:** (1) stability and crash tracking per game build,
  plus ship usage (M); (2) insurance claims timeline (S, needs re-checking
  against a named game version); (3) collision events, a Collisions panel and
  a "Refueling" mission type (S); (4) a parser audit command that counts which
  rules fire on your own logs (S to M); (5) a log-only cargo hauling board (L).
- **How:** as native Rust modules that watch log lines, the way deaths and the
  ledger were done. Carrying them as JavaScript would clash with Passport's
  rewrite of `LiveRelay.js`.
- **Needs Neo first:** crew/party and op participation store other players'
  ids and would share log data with peers or an outside site. That reverses
  the current rule that log-derived data stays on the machine.
- **Archive candidates (nothing deleted):** 6 old ancestor branches; 9
  branches fully merged into the fork's `master`; the 4 ported branches once
  Neo accepts the Rust versions; superseded `feature/ledger` and
  `feature/vehicle-collision-parser`; `cursor/cloud-env-setup-55c8`.

### Privacy finding that needs Neo

The fork is public on GitHub (checked 2026-12-03), and its `master` history has player handles in comments, docs and test
fixtures, plus a public-looking IP address in a test.
`feature/insurance-claims` and one test on `feat/stability-ship-usage` hold
ids that do not look like placeholders (verified that the text is there;
whether the values are real is inferred). Values are not quoted anywhere.
Archiving a branch does not remove them. Removing them needs a history
rewrite, which is destructive and is Neo's decision. Options: (a) leave as is;
(b) rewrite those branches' history and force-push them to the fork;
(c) make the fork private. The Rust branch itself is clean (verified).

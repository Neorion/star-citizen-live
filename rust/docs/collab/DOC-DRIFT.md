# Where the older documents are out of date, 2026-12-26

Do not trust the sentences below. **None of these files was corrected**,
except `HANDOFF.md`, where noted. Proof is in [`STATE.md`](STATE.md).

"Basis" is for the "true now" column: **verified** (checked today by a
command, or shown by CI, GitHub's automatic checks) or **inferred**.

## Disagreements that could mislead you

| # | File | What it says | What is true now | Basis |
|---|---|---|---|---|
| 1 | `HANDOFF.md`, section 3 (before today) | The feed "has never run against the live game", and also "connected" | It connected on 2026-12-24, on `bc16443` and `5b4fa7f`. No agent has read the values. **Fixed in this branch** | Verified |
| 2 | `HANDOFF.md`, section 4 (before today) | "Next: Neo turns it on" | Neo turned it on. Next is reading Cockpit in a live flight. **Fixed in this branch** | Verified |
| 3 | `rust/BRIEF.md`, "Star Citizen 5.0" | Telemetry features: "none has met the real game yet" | The reader connected. Whether each feature works live is still unknown | Verified |
| 4 | `rust/BRIEF.md`, "What waits on you", item 1 | "Turn on Game telemetry" | Done 2026-12-24 | Verified |
| 5 | `rust/PICKUP.md`, table row "5.0" | "not yet run against the live game" | Its own "U2 results" section says it connected | Verified |
| 6 | `rust/PICKUP.md`, U3 parts 1 and 2 | "Never run against the real game"; "any telemetry against the live game" not verified | A build with these features has been connected. What they showed was not checked | Verified |
| 7 | `rust/PICKUP.md`, U3 part 1 | "No sound was heard" | Neo asked for the beeps to be turned off, so sound probably plays on Windows | Inferred |
| 8 | `rust/docs/game-telemetry.md` (same text as in the app) | "Two things are saved": ship places and server health | The safety net also keeps a copy of a ship's last place, with its last 20 disconnects | Inferred (read from code) |
| 9 | `rust/PICKUP.md`, "Bringing in upstream features" | `feature/passport` is `dfbe14d`, merged | It moved to `5907e95` on 2026-12-21 and adds telemetry sharing. We have not merged that | Verified |
| 10 | `rust/README.md`, opening | "nothing is published as a release" | A public pre-release exists since 2026-12-19 | Verified |
| 11 | `rust/BRIEF.md`, "Installer" and "What waits on you", item 5 | "It is not published anywhere yet"; "Nothing is published until you decide" | Same pre-release, published on Neo's yes | Verified |
| 12 | `rust/docs/review-2026-12-03/README.md`, "Fix round status" | "Findings 9 to 17 are open" | 9 to 13 and 15 to 17 are recorded as fixed. **Only 14 is open** | PICKUP "Round 5" says so with named tests; the fixes were not re-checked today |
| 13 | `rust/README.md` and `rust/PLAN.md`, upstream check | A weekly check runs | It has never run on its schedule; the file is not on `master` | Verified |

## Old numbers and missing pieces

| # | File | What it says | What is true now | Basis |
|---|---|---|---|---|
| 14 | `rust/BRIEF.md`, "Tests" | "over 900" | 1,423 on Linux, 1,418 on Windows | Verified |
| 15 | `rust/PICKUP.md`, various | 1,378, 1,407 or 1,419 tests | Each was right on its day. Use row 14 | Verified (today's count) |
| 16 | `rust/README.md`, "Results so far" | 0.67 and 0.64 s; 61 and 59 MB | Latest Windows CI: 0.49 and 0.44 s; 72.5 and 58.0 MB | Verified |
| 17 | `rust/BRIEF.md`, "Speed" | "about 60 MB" | True only for CI with telemetry off (58 to 73 MB). Neo's PC showed 281 MB on `bc16443` with telemetry on | Verified |
| 18 | `rust/BRIEF.md`, tab table | No Safety net tab, no UI (user interface) profiles | Both are built | Verified in code |
| 19 | `rust/README.md`, "Folder layout" | Does not list `gc-cargo`, `gc-travel` or `gc-telemetry` | All three exist; there are 32 crates (Rust packages) | Verified |
| 20 | `rust/README.md`, "Build and run" | Needs Rust and Node | Also needs `protoc` (the Protocol Buffers compiler) since the telemetry reader was added | Verified (CI installs it for that) |
| 21 | `rust/README.md`, installer | The Node 26.13.0 installer test "runs again on the next push" | It has passed many times since | Verified |
| 22 | `rust/README.md`, "Screens" | "All 30 screenshots" | 43 picture files in `docs/screenshots` | Verified |
| 23 | `rust/PICKUP.md`, opening | "State as of 2026-12-03" | The file has sections up to 2026-12-24 | Verified |
| 24 | `rust/PICKUP.md`, "Where things stand", and `rust/PLAN.md`, "CI" | CI runs on macOS | macOS has been off since 2026-12-16. PICKUP says so further down | Verified |
| 25 | `rust/docs/review-2026-12-03/README.md`, "Gaps against the Electron app" | No group voice, group overlay, tray or idle lock | All four were built the same day | Built per PICKUP; not re-checked today |
| 26 | `rust/docs/cargo-load-planner.md` | "Neo had run no 5.0 contract yet" | Neo ran them on 2026-12-23 and the lines were read | Verified then, per PICKUP |

Claude Code's own Grok handoff is not in this list. Its loose points are in
[the inbox report](../inbox/2026-12-26-claude-state.md).

**To fix these:** the owner of a later "documents" job can work down the
tables. Nobody has been asked to yet.

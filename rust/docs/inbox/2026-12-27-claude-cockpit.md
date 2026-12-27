# Report from Claude Code: Cockpit on one screen, 2026-12-27

**Job:** replace the scrolling Cockpit with a fixed one-screen layout. Neo
approved the sketch and said "Build it". Design and reasons:
[`cockpit-one-screen.md`](../cockpit-one-screen.md).

## What changed

- `gc-app/src/cockpit.rs`: a fixed grid of cells (`Grid`), larger numbers, a
  compass strip, the tracked contract, and a bottom line of alerts.
- `gc-app/src/cockpit_ship.rs` (new): our own generic vehicle drawing on the
  shield ring. No game artwork, and nothing from any other app.
- `gc-app` feature `pictures`: test-only, draws the tab to `target/`.
- No new dependency, no change to telemetry, settings or the default look.

## First push failed GitHub's checks, then fixed

`1a6cf5f` failed `gc-telemetry --test boundaries` on Windows and Linux (run
52104985444): the new drawing file used `gc_telemetry`, and only listed files
may. The list was **not** changed. `cockpit_ship.rs` now gets plain numbers from
`cockpit.rs` and is private to it. Lesson: that test lives in another crate, so
running only `gc-app` tests misses it.

After the fix, on Neo's PC (verified): `gc-app` library 72 passed, `shell` 33,
`gc-telemetry` library 19, `boundaries` 6, none failed.

## Checked before the first push (verified, Windows, on Neo's PC)

| Check | Result |
|---|---|
| `gc-app` library tests, pictures included | 73 passed |
| The other `gc-app` test files | All passed except one, below |
| `cargo clippy -p gc-app --all-targets -- -D warnings`, `cargo fmt --check` | Clean |
| Pictures looked at by eye | In a ship, damaged, on foot and narrow in Hologram; in a ship in Clean and Flight Deck |

`perf_mode_writes_a_report_without_a_window` failed: history did not finish
loading in 60 seconds. `rust/PICKUP.md` already records this failure on this PC
with an older build. I did not rerun an older build to compare.

## Not checked

- The real window, live telemetry, and memory or processor use.
- The Bridge look: its picture was made but not looked at.
- macOS.

## After the fix (verified)

- GitHub run 52108061253 on `8ef72c1`: 7 of 7 passed on the second try. The first
  try failed only `gc-voice-rtc --test mesh`
  (`two_meshes_connect_and_audio_flows_both_ways_in_order`, "a got 19" of 20).
  The voice code is unchanged since `5b4fa7f`, and the test passed 7 of 7 times on
  Neo's PC. Probably an unreliable test (inferred); worth a look if it recurs.
- All tests on Neo's PC: 1,423 passed, 1 failed (`perf_mode`, known there).
- `8ef72c1` is in the test app with the Hologram look on. It starts and
  responds; 177 MB about 20 seconds after launch, telemetry on, game closed.
  That is one early reading, not a settled measurement.
- Only the identity screen was seen. Nobody has looked at the Cockpit tab there
  yet.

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
- GitHub's checks on the fix had not finished when this was written.

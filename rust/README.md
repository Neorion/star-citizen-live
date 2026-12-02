# GoonCitizen, Rust rebuild

This folder holds a native Rust rebuild of the GoonCitizen desktop app. It
lives on the `rust-rebuild` branch of Neo's fork and does not change the
Electron app next to it.

**Why:** the Electron app runs the log reader, the history store and the
local web server inside Electron's main process, re-reads the log archive at
launch, and rewrites its whole history file every couple of seconds. On some
Windows machines that makes the PC lag right after startup. The rebuild moves
that work into a small native program and keeps the Fabric and Passport
features in a Node sidecar so they keep working unchanged.

**Status:** Wave 0 (contracts, specs and golden files) is done. Nothing here
replaces the Electron app yet.

## Layout

| Path | What it is |
|---|---|
| `crates/gc-model` | Shared types every other crate uses. Tested against the golden files. |
| `crates/gc-*` | One crate per part of the app; scaffolds until their wave builds them. |
| `docs/port-specs/` | What each part of the JS app does, with file and line references, written for the agents that port it. |
| `golden/fixtures/` | Sample `Game.log` files (player names and ids replaced with placeholders). |
| `golden/expected/` | What the current JS app produces from those fixtures. The Rust port must match. |
| `golden/gen.js` | Regenerates `golden/expected/` from the JS. Never hand-edit the outputs. |
| `tools/measure-electron.ps1` | Read-only script to measure the current app on a Windows PC. |
| `PLAN.md` | Waves, gates and how the agents work. |
| `DECISIONS.md` | Every decision taken, and the ones still open. |

## Commands

```
cd rust
cargo test --workspace          # contract tests against the golden files
cargo run -p gc-app             # the app (a placeholder until Wave 2)
```

Regenerate the golden files from the repo root with `node rust/golden/gen.js`
after any change to `functions/parser.js` or `functions/cumulativeHistory.js`.

## House rules

- No player handle, GEID, account id, session id, IP address or user path in
  any commit. Fixtures use `TestPilot`, `900000000xxx` ids and documentation
  IP addresses.
- Data read from a real log stays on the machine it came from.
- Label findings as verified or inferred; never overclaim.
- Nothing is merged into anyone else's branch by an agent.

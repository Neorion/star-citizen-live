# Build plan

Full proposal (why, options, risks): the Claude Doc "GoonCitizen in Rust:
proposal and build plan". This file is the working copy the agents follow.

## Shape

One native Rust program (`gc-app`) plus the existing Fabric code running as a
Node sidecar that `gc-bridge` starts and stops. `gc-server` answers on the
same `/services/star-citizen/...` routes as today so the web dashboard and any
peers keep working.

```
Game.log -> gc-tail -> gc-parse -> bus -> gc-store (SQLite)
                                     \-> gc-app (egui window), gc-overlay
                                     \-> gc-server (HTTP + live updates) <-> gc-bridge <-> Node sidecar (Fabric, Passport)
```

## Waves and gates

A wave starts only when the previous wave's gates pass on CI.

| Wave | Work | Gate |
|---|---|---|
| 0 (done) | Contracts in gc-model, port specs, golden files, scaffold, CI | `cargo test` round-trips every golden line and history file, ids reproduce bit for bit |
| 1 (done) | gc-parse, gc-tail, gc-store, gc-ui-kit (4 agents in parallel) | gc-parse golden test un-ignored and passing; gc-store counts equal the JS counts and survive a crash mid-write; gc-tail follows a growing and rotating file with no polling; ui-kit headless widget tests; end-to-end test (tail, parse, store) reproduces the JS history |
| 2 (2a, 2b and 2c done; 2d: fleets, files, profiles, search, server routes for the owner features) | gc-app (live feed, history, Passport and Fabric screens), gc-overlay, gc-capture, gc-bridge + gc-server, local sidecar mode in the fork's JS | Every local route in `server.md` answers like the JS (route inventory test); sidecar starts and stops cleanly; screenshot tests per screen |
| 3 | Installer (MSI) and updater, performance harness | Targets below met on a Windows runner and on Neo's PC |

## Performance targets

- Idle CPU under 1 percent with the game closed.
- Under 150 MB of memory while playing.
- Live feed on screen within 3 seconds of launch, whatever the archive size.
- No full rewrite of history on new lines; no archive re-read at launch.

## How the agents work

- The orchestrator owns `gc-model`, this file and `DECISIONS.md`. Workers do
  not change shared types; they ask in their report.
- Each worker gets: its port spec, the gc-model types, the golden files and
  its gate. Not the whole JS source.
- At most 4 workers per wave. Cheaper models for mechanical ports, the
  strongest model for gc-store, gc-bridge and reviews.
- Worker reports stay under 200 words: what passed, what failed, questions.
- A worker may not edit golden files. If the JS output looks wrong, it
  records that in `DECISIONS.md` as an open question.

## CI

`.github/workflows/rust.yml` builds, lints and tests on Windows, Linux and
macOS for any change under `rust/`.

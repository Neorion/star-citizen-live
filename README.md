# GoonCitizen: a Star Citizen companion app, rebuilt in Rust

![GoonCitizen: the Home screen, live feed, map, mining calculator and fleets](rust/docs/hero.png)

GoonCitizen reads the Star Citizen `Game.log` (read-only) and turns it into
your play history: missions and outcomes, deaths, quantum travel, sessions,
a ledger, mining and an activity heatmap. On top of that it runs a
peer-to-peer layer for groups, chat, shared contracts, fleets and files over
the Fabric network, with Fabric Passport as your identity.

This branch (`rust-rebuild` of `Neorion/star-citizen-live`) is a native
rebuild of the desktop app. The log reader, the history store, the local web
server and the whole user interface are written in Rust. The Fabric network
and Passport identity features still run on the app's own JavaScript, as a
small background program (a "sidecar") that the Rust app starts and controls.

> **Status.** Every screen of the Electron app is ported and tested. Nothing
> is published as a release yet: the Windows installer is built and tested
> by continuous integration (CI) on every push, as a download for testing.

## Why a rebuild

On some Windows PCs the Electron app made the whole machine lag right after
startup, even with the game closed: it re-read the whole log archive when the
last save went wrong, rewrote its history file every couple of seconds,
scanned drives C to Z on the main thread and polled the keyboard every 40 ms
for push-to-talk. The Rust app reads only new log lines, keeps history in a
small SQLite database updated line by line, and does no scanning or polling.

Measured on a GitHub Windows test machine with a synthetic 4 GiB log archive
(verified; the same measurement on a real slow PC is still to do):

| Measure | Target | Result |
|---|---|---|
| Launch to live feed on screen | under 3 s | about 0.65 s |
| Memory while running | under 150 MB | about 60 MB |
| Idle CPU with the game closed | under 1 % | 0.01 % |
| Log archive re-read on the next launch | none | none |

## What it does

- **Live log following** of `Game.log` and `logbackups`, with automatic
  install and channel detection (LIVE, PTU, EPTU, HOTFIX, TECH-PREVIEW).
- **History that survives restarts**: missions, deaths, sessions, quantum
  hops, incapacitations, CrimeStat, heatmap; all-time by default.
- **Insights**: classified deaths, shard tracking, a spend and income ledger,
  a mining calculator, pilots and factions.
- **In-game overlay** and optional screen capture.
- **Fabric network** (through the sidecar): Federation groups, global and
  group chat, contracts with officer validation, fleets, presence, a test
  network wallet, a file exchange, and Fabric Passport identity with linked
  signers.
- **Local web dashboard** on `http://127.0.0.1:3041`, answering on the same
  routes as the Electron app.

> **Kills:** the game stopped logging kills after Star Citizen 4.3.0, so the
> kill feed only fires on older logs.

## Build and run

You need Rust (install with [rustup](https://rustup.rs)) and, for the Fabric
and Passport features, Node.js 26.13.0 (the version `package.json` asks for).
Without Node the app still runs; the Fabric screens say the sidecar is off.

```bash
# from the repository root: the JavaScript the sidecar runs
npm ci --omit=dev --allow-git=all

cd rust
cargo test --workspace     # every test
cargo run -p gc-app        # the app
cargo run -p gc-app -- --self-check   # Node, Fabric packages, sidecar health
```

Star Citizen writes logs only on Windows. On macOS or Linux, make a
synthetic log archive to try the app with:

```bash
cargo run --release -p gc-perf -- gen --out ./gc-demo --size 200MiB
GC_DATA_DIR=./gc-demo-data cargo run --release -p gc-app
# then Settings > Game log > Choose file: ./gc-demo/StarCitizen/LIVE/Game.log
```

More detail (Windows installer, updates, speed test, upstream sync, the
sidecar): [`rust/README.md`](rust/README.md).

## Repository layout

| Path | What it is |
|---|---|
| `rust/` | The Rust app: crates, tests, golden files, installer and tools |
| `rust/README.md` | How the Rust app fits together, with screenshots |
| `rust/PICKUP.md` | State, rules and open decisions, for whoever picks the work up |
| everything else | The upstream GoonCitizen JavaScript app (currently its `feature/passport` branch) plus five small fork patches that add the sidecar mode. The Rust app runs it as the sidecar. |

The JavaScript app's own documentation is in [`AGENTS.md`](AGENTS.md) and
upstream at
[GoonCitizen/star-citizen-live](https://github.com/GoonCitizen/star-citizen-live).
Upstream features come in with the sync tool in
[`rust/tools/upstream-sync/`](rust/tools/upstream-sync/README.md).

## License

MIT (see [`LICENSE`](LICENSE)). Forked from `martindale/star-citizen-live`
(upstream `GoonCitizen/star-citizen-live`); originally built with
[Fabric](https://fabric.pub) by Fabric Labs.

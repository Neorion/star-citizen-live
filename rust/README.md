# GoonCitizen-rs: the GoonCitizen desktop app, rebuilt in Rust

![GoonCitizen-rs: the Home screen, live feed, map, mining calculator and fleets, with launch speed, memory and idle CPU figures](docs/hero.png)

This folder holds a native rebuild of the GoonCitizen desktop app. The log
reader, the history store, the local web server and the whole user interface
(UI) are written in Rust, with the window drawn by egui (a Rust UI library).
The Fabric peer network and Passport identity features keep running on the
app's own JavaScript (JS), started as a small background program (a
"sidecar") that the Rust app controls. The JS beside this folder is upstream
GoonCitizen's (currently `feature/passport`) plus five small fork patches.

It lives on the `rust-rebuild` branch of the fork
`Neorion/star-citizen-live`. Nothing from here goes to the upstream
GoonCitizen repositories, and nothing is published as a release.

> **Picking this up as an agent?** Read [`PICKUP.md`](PICKUP.md) first. It
> has the current state, the rules, how to build and test on each system,
> and the open decisions.

## Why rebuild it

On some Windows PCs the Electron app makes the whole machine lag right after
startup, even with the game closed. Reading the code found these causes
(verified in the code; their effect on the slow PC is inferred, not yet
measured there):

- It re-reads the whole log archive at launch if the last save went wrong.
- It rewrites its whole history file every couple of seconds.
- It scans drives C to Z on the main thread.
- With the default push-to-talk setting it starts PowerShell, compiles a
  helper and polls the keyboard every 40 ms for as long as it runs.

The Rust app reads only new log lines, keeps history in a small database
(SQLite) that it updates line by line, and does no scanning. It reads the
push-to-talk key in-process, only while you are in a voice call in
push-to-talk mode.

## Results so far

Measured on a GitHub Windows test machine with a synthetic 4 GiB
(gibibyte) log archive, two launches each (verified):

| Measure | Target | Result |
|---|---|---|
| Launch to live feed on screen | under 3 s | 0.67 s and 0.64 s |
| Memory while running | under 150 MB (megabytes) | 61 MB and 59 MB |
| Idle CPU (central processing unit) with the game closed | under 1 % | 0.01 % |
| Archive re-read on the second launch | none | none |

The same measurement on the slow PC itself is still to do (see
[`PICKUP.md`](PICKUP.md), open decisions).

## How it fits together

```mermaid
flowchart LR
    log["Game.log and logbackups"] --> tail["gc-tail<br/>follows the log"]
    tail --> parse["gc-parse<br/>turns lines into events"]
    parse --> core["gc-core<br/>event bus and workers"]
    core --> store[("gc-store<br/>SQLite history")]
    core --> ui["gc-app<br/>egui window"]
    core --> overlay["gc-overlay<br/>in-game overlay"]
    core --> server["gc-server<br/>local web server<br/>127.0.0.1:3041"]
    server <--> bridge["gc-bridge<br/>starts and supervises"]
    bridge <--> sidecar["Node sidecar<br/>the app's own JS<br/>SC_MODE=sidecar"]
    sidecar <--> fabric(("Fabric peer network<br/>and Passport"))
    ui --> server
```

- **gc-server** answers on the same `/services/star-citizen/...` routes as
  the Electron app, so the web dashboard and peers keep working. Routes it
  doesn't own pass through to the sidecar.
- **The sidecar** is the app's own JS relay running headless with Node
  (`SC_MODE=sidecar`). It listens only on the local machine and needs a
  per-launch token. The `@fabric/*` packages are used exactly as pinned in
  `package.json`; they are not changed, copied or rewritten.
- **The Rust app owns history.** The sidecar keeps history in memory only and
  gets raw log lines from the Rust app.

### How upstream features flow in

```mermaid
flowchart LR
    up["Upstream GoonCitizen<br/>master, feature/passport<br/>(read-only)"] -->|"sync.py sync"| sb["Local sync branch<br/>upstream tree<br/>+ our 5 JS patches<br/>+ rust/"]
    sb --> rep["Report<br/>what changed,<br/>what needs a Rust port"]
    rep --> port["Port the listed items<br/>parser, routes, screens"]
    port --> gate{"Tests pass?"}
    gate -->|"yes, and Neo agrees"| rr["rust-rebuild"]
    gate -->|no| port
```

The fork carries only five small patches to the JS (the sidecar mode). Every
other upstream change comes in as is. A weekly check
(`.github/workflows/upstream-drift.yml`) runs the sync against upstream
`master` without changing anything and keeps the report. Details:
[`tools/upstream-sync/README.md`](tools/upstream-sync/README.md) and
[`docs/upstream/`](docs/upstream/).

## Screens

Every screen of the Electron app is ported, including Passport, Fabric,
the map, deaths, ledger, fleets and files. Screenshots use a synthetic log
archive (placeholder pilots `TestPilot`, `TestPilotTwo`, `Outlaw-Joe`) and a
throwaway demo identity.

| | |
|---|---|
| ![Home, signed in](docs/screenshots/02b-home-signed-in.png) **Home** (signed in): mission outcomes, by type and by faction | ![Live feed](docs/screenshots/10-network-live-feed.png) **Live feed**: friendly names, filters, raw lines on request |
| ![Quantum travel](docs/screenshots/03-home-quantum.png) **Quantum travel**: hops and destinations | ![Pilots](docs/screenshots/04-home-pilots.png) **Pilots**: per-pilot table and comparison |
| ![When you fly](docs/screenshots/06-home-when-you-fly.png) **When you fly**: activity heatmap | ![Deaths](docs/screenshots/07-deaths.png) **Deaths**: classified deaths with filters |
| ![Map](docs/screenshots/16-map.png) **Map**: universe view | ![Mining](docs/screenshots/09-mining.png) **Mining calculator** |
| ![Fleets](docs/screenshots/17b-fleets-signed-in.png) **Fleets** with presence | ![Groups](docs/screenshots/20-groups.png) **Groups** |
| ![Chat](docs/screenshots/21-chat.png) **Global chat** | ![Contracts](docs/screenshots/19-contracts.png) **Contracts board** |
| ![Wallet](docs/screenshots/25-wallet.png) **Wallet** (test network) | ![Files](docs/screenshots/26-files.png) **Files** (Document Exchange) |
| ![Onboarding](docs/screenshots/01b-onboarding-fabric-on.png) **First run**: create or import an identity | ![Unlock](docs/screenshots/24-identity-locked-unlock.png) **Unlock** at launch |
| ![Network peers](docs/screenshots/22-network-peers.png) **Network > Peers** | ![Settings](docs/screenshots/23-settings-identity.png) **Settings > Identity and presence** |
| ![Overlay](docs/screenshots/14-overlay.png) **In-game overlay** (300 x 420) | ![Settings overlay](docs/screenshots/13-settings-overlay.png) **Settings > Overlay** |
| ![Voice panel](docs/screenshots/15a-voice-panel-talking.png) **Group voice panel** (headless render) | ![Voice settings](docs/screenshots/15c-voice-settings-ptt.png) **Settings > Voice** (headless render) |
| ![Stability](docs/screenshots/27-stability-health.png) **Stability: session health per game build** (headless render, sample data) | ![Ship usage](docs/screenshots/27b-stability-ships.png) **Stability: hours per ship** (headless render, sample data) |

All 30 screenshots, with what each shows: [`docs/screenshots/index.md`](docs/screenshots/index.md).

## Build and run

You need Rust (install with [rustup](https://rustup.rs)) and, for the Fabric
and Passport features, Node 26.13.0 (the version `package.json` asks for).

```bash
# from the repository root: the JS the sidecar runs
PUPPETEER_SKIP_DOWNLOAD=1 ELECTRON_SKIP_BINARY_DOWNLOAD=1 npm ci --omit=dev --allow-git=all

cd rust
cargo test --workspace     # every test
cargo run -p gc-app        # the app
```

The app finds Node on your `PATH` and the JS by walking up from where you run
it, so running from inside the repository just works. Without Node the app
still runs; the Fabric and Passport screens say the sidecar is off.

Star Citizen runs only on Windows, so on macOS or Linux make a synthetic log
archive to try the app with:

```bash
cargo run --release -p gc-perf -- gen --out /tmp/gc-demo --size 200MiB
GC_DATA_DIR=/tmp/gc-demo-data cargo run --release -p gc-app
# then Settings > Game log > Choose file:
#   /tmp/gc-demo/StarCitizen/LIVE/Game.log
```

`GC_DATA_DIR` keeps the try-out data apart from your real data folder.

More commands (speed test, Windows installer, release signing, upstream
sync) are in [`PICKUP.md`](PICKUP.md).

## Windows installer and updates

- **Installer:** a per-user Microsoft Installer package (MSI) built with
  WiX (Windows Installer XML) 5. It bundles the official Node 26.13.0 and the
  app's JS. A CI (continuous integration) test installs it, upgrades over an
  older version, runs the self-check (Node, `@fabric` packages, sidecar
  health) and uninstalls it; it passed with Node 24.15.0 (verified) and runs
  again with 26.13.0 on the next push. It is built on every push
  as a workflow download, not published.
- **Updates:** built in and off by default. They install only an MSI signed
  with the app's release key, and today's key is a placeholder, so every
  update is refused until a real key is chosen.

## Folder layout

| Path | What it is |
|---|---|
| `crates/gc-model` | Shared types every crate uses, tested against the golden files |
| `crates/gc-parse`, `gc-tail`, `gc-store` | Log parser, log follower, SQLite history |
| `crates/gc-core` | Event bus, workers, replay |
| `crates/gc-server`, `gc-bridge` | Local web server; sidecar start, supervision and client |
| `crates/gc-app`, `gc-screen`, `gc-ui-kit` | App shell, screen interface, design kit |
| `crates/gc-screens-*` | Screens: local, identity, social, places, fleets, files |
| `crates/gc-insights`, `gc-ledger` | Deaths and shards; ledger and mining |
| `crates/gc-stability` | Crashes and disconnects per game build, hours per ship (local only, no player ids) |
| `crates/gc-safety` | Disconnect safety net: what was at risk when the game dropped you, and a recovery checklist (local only, no player ids) |
| `crates/gc-overlay`, `gc-capture` | In-game overlay; screen capture |
| `crates/gc-voice`, `gc-voice-rtc`, `gc-audio`, `gc-ptt`, `gc-screens-voice` | Group voice: session and settings, WebRTC (Web Real-Time Communication) mesh, microphone/speakers and Opus, push-to-talk keys, voice screens |
| `crates/gc-update`, `gc-perf` | Updater; synthetic archive and speed test |
| `golden/` | Sample logs and what the Electron app's JS produces from them; the Rust port must match |
| `docs/port-specs/` | What each part of the JS does, for the agents that port it |
| `docs/sidecar.md` | The sidecar mode in detail |
| `docs/upstream/` | Upstream sync reports |
| `tools/installer/` | MSI bundler, WiX source and the install test |
| `tools/upstream-sync/` | The upstream sync tool and the JS patch series |
| `tools/sign-release/` | Release key and signing tool |
| `tools/measure-*.ps1` | Read-only measurement scripts for a Windows PC |
| `PLAN.md`, `DECISIONS.md`, `UPSTREAM.md` | Build plan, every decision taken and open, upstream base |
| `PICKUP.md` | Hand-off guide for the next agent |

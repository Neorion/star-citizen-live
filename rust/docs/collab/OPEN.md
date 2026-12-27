# Open decisions and work in flight, 2026-12-26

**Neo decides all of these.** The recommendations are Claude Code's advice,
not approval. Facts behind them are in [`STATE.md`](STATE.md).

## Work in flight

| Job | Owner | State |
|---|---|---|
| Code review of the Rust app at `5b4fa7f` | **Grok Build** (chosen by Neo) | Brief delivered 2026-12-26. No findings on GitHub yet: no review branch and no findings file on `rust-rebuild` (verified). Whether it has started is not known |
| These shared notes | Claude Code | Done. On `rust-rebuild` at `aec1d59` |
| Original ship model specs | Grok Build | Done 2026-12-26 on branch `cursor/original-ship-model-specs-afdd`. Specs only, in `rust/docs/models/`. No models drawn |

Nobody is changing app code, as far as GitHub shows. The open pull requests
#20 and #21 are for the older Node app and wait on Neo.

## Decisions waiting on Neo

### 1. Upstream now shares telemetry with other players (new)

The original app's `feature/passport` branch added telemetry on 2026-12-21,
and can send some of it to peers. Our rule is that telemetry stays on this
PC. Its own notes say the sharing goes beyond the game maker's terms.

| Option | What it means |
|---|---|
| A. Hold the sync, keep our rule | We stay on the current JavaScript. We miss the commit's mission and payout fixes for now |
| B. Sync, but keep telemetry out | Take the fixes, switch the new telemetry part off in our helper, refuse telemetry from peers, and test both |
| C. Sync as it is | Two telemetry readers in one app, and sharing that may break the terms Neo accepted |

**Recommendation: A now, then B** when the fixes are wanted. Not C. Neo may
also want to raise it with Eric, the original app's author; agents do not
contact upstream.

### 2. Support and privacy contact for the telemetry feature

The game maker's terms ask for a contact before release. The app has none, so
no public build with telemetry can go out.

| Option | What it means |
|---|---|
| A. A new address used only for this app | Keeps Neo's own address private. Someone must read it |
| B. The project's GitHub issues page | Free and quick, but public: bad for a privacy question |
| C. Both: issues for help, the address for privacy | A little more to look after |

**Recommendation: C.** Neo creates the address; agents do not.

### 3. Signing key and the next public build

Two different things are both called "signing":

- **Update key:** lets the app trust its own updates. Today it is a
  placeholder, so every update is refused.
- **Windows code signing:** stops the "unknown publisher" warning. It usually
  costs money, and nobody has priced it for this project.

| Option | What it means |
|---|---|
| A. No new public build yet | Testers stay on the 2026-12-19 build, 40 commits behind |
| B. A new unsigned pre-release | Quick once the contact exists. Windows still warns, and there are no automatic updates |
| C. Set up the update key first, then release | Safer updates later. Neo keeps the key offline with a backup |

**Recommendation: A until** Grok's findings are sorted, the contact is named
and one live telemetry flight has been checked. **Then B.** Choose the key
before switching on updates. Every release or tag needs Neo's explicit yes.

### 4. Ship models and the artwork licence

Neo finds the ship visuals too basic. On 2026-12-26 he chose original
models for the full fleet: a cargo schematic first, then an original hull.
The specs for that work are in [`../models/`](../models/README.md). No model
has been drawn. The app still draws cargo grids itself.

The telemetry licence grants no game artwork, and other uses need written
permission (verified in our copy). The Fan Kit agreement is behind a sign-in
and has not been read. Spooner Systems models were taken from game files and
may not be copied into this app.

Still waiting on Neo, before any model is shown in a public build:

| Option | What it means |
|---|---|
| A. Read the Fan Kit agreement | Free. Neo must sign in. It may settle the question |
| B. Ask the game maker for written permission | The clearest answer, but slow |
| C. Load game models without permission | Best look, real risk to the telemetry licence |
| D. Draw the original models from the new specs | The path Neo chose for the specs. A public build still needs his yes |

**Recommendation: keep game models and Spooner models out. Draw from the
specs only after Neo says the modeling job may start. A public build still
waits on A or B, or on Neo's explicit yes.** Not C.

### 5. Finding 14: the weekly upstream check

The check has never run on its schedule: GitHub runs schedules only from
`master`, and the file is not there (verified: GitHub answers "not found").
It also watches upstream `master` by default, which has not moved since August.
**So even a working check would have missed the 2026-12-21 change.**

| Option | What it means |
|---|---|
| A. Put the file on `master`, watching `feature/passport` | Runs weekly by itself. One small change to `master`. Its actions should be pinned to exact versions first, as `rust.yml` already does |
| B. Every agent runs one read-only command before starting | Works today, but relies on memory |
| C. Leave it | Upstream changes are found by luck |

**Recommendation: B now** (the command is in `STATE.md`, "Upstream") **and A
when Neo agrees to touch `master`.**

### 6. Private data in old public branch history

The 2026-12-03 review reported that older public branches hold data that
looks personal. Whether the values are real is **inferred**. It was not
checked again today. The Rust branch was reported clean at that time.

| Option | What it means |
|---|---|
| A. Leave it | Nothing breaks. The data stays public |
| B. Rewrite those branches | Removes it from the branches. Cannot be undone, and copies may remain elsewhere |
| C. Make the repository private | Hides it, but also the public download. This repository is a fork, and GitHub limits changing a fork to private (not checked for this one) |

**Recommendation: first a private check**, reported to Neo only, of whether
the values are real. If they are, B. Never quote the values in the repository.

### 7. What comes first: Cargo, or this code review?

| Option | What it means |
|---|---|
| A. Review first, then Cargo | Safest, but Cargo waits |
| B. Cargo now, review later | Players see progress sooner. Hidden bugs stay longer |
| C. Both: the review only reads, Cargo is the first thing built | No clash, as long as the review changes no code |

**Recommendation: C, with one rule:** a serious finding about keys, privacy or
lost data goes ahead of Cargo. The first Cargo step costs little: one 5.0
hauling run with the board open, plus one 5.0 contract screenshot from Neo.
That tests what is built before adding more.

### 8. Map, insurance and group play: waiting

| Item | Where it stands | Recommendation |
|---|---|---|
| Better Map | Ideas are in `rust/BRIEF.md`. Neo has not picked. The Map tab is hidden when the helper is off | Wait until after Cargo. Start with "You are here" and showing the log-based parts without the helper |
| Insurance claims | Exists only for the older Node app (pull request #20). 5.0 logs have ship claim lines that no Rust rule reads | Wait. Small job later |
| Group play (crews, shared operations) | Would send other players' data around | Wait. Needs decision 1 and a privacy rule first |

The options for each are the same: start now, wait, or drop.

### 9. Smaller ones

- **Memory check on Neo's PC:** may an agent start the test app and measure it
  while Neo plays? Recommended; it is the largest unknown.
- **Privacy text:** add the safety net's saved ship place to the "what is
  saved" text? Recommended. See `STATE.md`, "Telemetry".
- **Older ones still open:** look and feel, Fabric package pins, beside or
  instead of the Electron app. See `rust/PICKUP.md`, "Open decisions".

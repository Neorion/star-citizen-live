# Branch backlog review: what to bring into the Rust rebuild

Date: 2026-12-02. Repository: the fork (`origin`) of the GoonCitizen Star Citizen companion app.
Method: read-only `git log`, `git show` and `git diff` against each branch's merge base, plus searches of
the Rust code on `origin/rust-rebuild` and of upstream `feature/rsi` and `feature/passport`. Nothing was checked out,
built or run.

Labels: **verified** = I read it in the diff or the code; **inferred** = my reading or estimate, not checked by
running anything.

---

## 1. Plain-English summary

- The 28 branches fall into **three families** (verified from merge bases):
  1. **The "RSI line"**: built on upstream's `feature/rsi` (the same base the Rust rebuild uses). Seven branches:
     deaths, ledger (spend and income), shard capture, cargo board, op participation, stability and ship usage,
     vehicle collision.
  2. **The fork's own "zero-dependency" app** on `origin/master`: a different, older code layout (`app/parser.js`,
     `app/server.js`) with no Electron and no Fabric (Fabric is the peer-to-peer library upstream uses).
     About a dozen branches are already merged into it: cargo router, crew/party, stability/session health,
     parser audit, backlog docs. Two more (insurance claims, the older ledger) sit just above it.
  3. **Old history**: six branches from June 2026 or earlier (analysis dashboard, faction, Discord, Fabric 0.1.0,
     Fabric-free milestone 1). They are already part of both upstream and the Rust branch. Nothing to do.
- **Already in Rust (verified):** Deaths (`feat/death-report`), Ledger (`feat/ledger`), Shard capture
  (`feat/shard-capture`) and the Mining calculator (`feature/mining-calculator`) were ported natively. The Rust code
  names the exact branch tips it copied. These four branches can be archived once the owner is happy with the Rust versions.
- **Not in Rust, not upstream, still worth having** (in my suggested order):
  1. **Stability / session health**: crashes and disconnects per game build. Cheap and unique. The fork's `master` version
     catches real crashes; the RSI-line version only guesses.
  2. **Insurance claims timeline**: one log line, a count of claims over time. Small.
  3. **Collision events and the "Refueling" mission type**: small additions. The deaths feature already reads
     collision lines internally.
  4. **Parser audit tool**: counts how often each parser rule fires on your own logs. It turns the "verified" honesty
     rule into something you can measure.
  5. **Ship usage**: which ships you fly and how often. Small once stability is done.
  6. **Cargo hauling board**: big (about a week). It needs your decision on scope, because the optical character
     recognition (OCR) import and the optional cloud OCR are large extras.
  7. **Crew / party** and **op participation**: these involve other players' identities and sharing over the peer
     network. They need a privacy decision before anyone builds them.
- **Superseded (verified):** the fork's quantum-travel rules (upstream already has the same three rules, and Rust has them).
  The fork's older ledger (`feature/ledger`, replaced by `feat/ledger`). The fork's own peer "mesh" (inferred:
  replaced by upstream's Fabric integration, which Rust reaches through its Node sidecar).
- **Upstream (verified):** none of the fork's feature branches reached upstream `feature/rsi` or `feature/passport`.
  `feature/passport` does not touch the log parser. It does rewrite `services/LiveRelay.js` (about 1,500 lines
  changed), so any feature carried as JavaScript would conflict there.
- **Privacy finding (verified that the text is there; inferred whether the values are real):** the fork's `master`
  history contains player handles in code comments, docs and test fixtures, plus a public-looking IP (Internet
  Protocol) address in a test. `feature/insurance-claims` adds test values shaped like real entitlement ids (claim
  ids that embed account or entity numbers), not obvious placeholders. One test on
  `feat/stability-ship-usage` has a similar id. Nothing is quoted here. Any port must use the placeholders in
  `rust/golden/fixtures`.

---

## 2. Branch table

Effort to port into Rust: **S** = under a day, **M** = 1 to 3 days, **L** = about a week (inferred estimates with agents
doing the work, not counting review). "Rust" means native code under `rust/` on `origin/rust-rebuild`.

### 2a. RSI-line feature branches (same base as Rust)

| Branch | Last commit | What it adds | Where it already lives | Status | Effort |
|---|---|---|---|---|---|
| `feat/death-report` | 2026-11-25 | Deaths tab: rebuilds each of your own deaths from Game.log (cause, timeline, position, gear left behind). Store, HTTP routes, preview script, log-scrubbing script, scrubbed fixture. Also adds the `vehicle:collision` parser rule. | **Rust** (verified: `gc-insights/src/deaths/*` says "ports the fork's feat/death-report, tip 9eb59e9"; tests ported). The `vehicle:collision` *feed event* is **not** in Rust's parser (verified: not among gc-parse's event kinds). Rust reads FatalCollision lines inside the deaths module instead. | Ported (collision feed event: see `feature/vehicle-collision-parser`) | done |
| `feat/ledger` | 2026-11-25 | Ledger tab: kiosk and terminal buys, commodity buys and sells, refinery orders, place names with confidence, CSV (comma-separated values) export, "name it" corrections. | **Rust** (verified: `gc-ledger` names `feat/ledger cc242ee`). Gaps: the wiki place-name fallback is not ported (verified, in crate docs). The item-name fix the handoff lists as outstanding (rows show an id even when the line has `itemName`) is probably still open (inferred: no `itemName` handling found in `gc-ledger/src`). | Ported, two small follow-ups | S (follow-ups) |
| `feat/shard-capture` | 2026-11-25 | Off-by-default capture of shard joins, server handoffs and authority losses. | **Rust** (verified: `gc-insights/src/shards/*` names tip 023cf55). Rust also adds a Shards screen the JS lacked. | Ported | done |
| `feature/vehicle-collision-parser` | 2026-09-06 | One parser rule, `vehicle:collision` for `<FatalCollision>`, `verified:true` across 236 lines on builds 4.3.0 to 4.8.0, explicitly **not** confirmed on 4.9.0. Adds the `GLSN` ship prefix. | The same rule is inside `feat/death-report` (verified) and on fork `master` (as `app/parser.js`). Not upstream. Rust: used only inside deaths, not emitted as a feed event (verified). | Partly ported | S |
| `feat/stability-ship-usage` | 2026-08-20 | Session-health rollup per build (crashes = "no disconnect line before file end", marked `inferred`) and per-ship usage rollup (hour-bucket presence, marked `inferred`). Panels and routes. **Also carries the op-participation commit** (verified: it contains 5a3f75f). | Nowhere upstream. Not in Rust (verified: no `shipUsage`/`sessionHealth` in rust crates). Based on upstream's Aug-14 commit `a96d5ae`, not `b9c88e6`. | Port (but use master's crash signal, see below) | M |
| `feat/op-participation` | 2026-08-26 | Op window → per-member participation and an advisory loot-split suggestion. Opt-in "Verseview" beacon POST (an HTTP send to a third-party site) on quantum arrival, with a bearer token kept in a secrets file. Shares quantum and ship-use events to peers over Fabric. | Nowhere upstream, not in Rust (verified). Based on `a96d5ae`. | Needs owner decision (sharing log data off the machine conflicts with the Rust rule "log-derived data stays local") | L |
| `feat/cargo-log-board` | 2026-08-23 | Log-derived hauling board: three new parser rules (`cargo:accept`, `cargo:deliver`, `mission:dropoff`, all `verified:true` "real corpus + live 4.8.0 logs"), route builder, a 2,200-line UEX reference file (UEX is a community trading-data site), UEX client, Cargo tab. | Nowhere upstream, not in Rust (verified: no cargo code in rust crates). Based on `a96d5ae`. | Port (scope choice) | L |

### 2b. The fork's own app (`origin/master` line, `app/` layout)

| Branch | Last commit | What it adds | Where it already lives | Status | Effort |
|---|---|---|---|---|---|
| `master` (fork) | 2026-09-07 | The zero-dependency app plus everything merged below. Also (from branches no longer present): Fabric "mesh" work streams 1 to 5, a FatalCollision rule plus a **Collisions panel**, a **"Refueling" mission type** (marked "new in 4.8.0"), and **quantum-travel** route/select/arrive rules. Holds `BACKLOG.md` (B-001 to B-019). | Master only. Quantum: upstream has the same three rules (verified: BACKLOG B-019 says so, and Rust's gc-parse has `quantum:route/select/arrive`). Refueling type: not upstream, not Rust (verified: no `Refuel` in rust crates or upstream `functions/`). Mesh: not ported (inferred superseded). | Mixed: quantum superseded; mesh superseded (inferred); collisions panel and Refueling worth porting | S (collision + Refueling) |
| `feature/cargo-router` | 2026-08-29 (merged) | The big cargo feature: mission-centric board, pickup→dropoff routing, session reconciliation, manual entries, snooze/pin/notes, OCR import from screenshots (in the browser), folder watch, optional **cloud OCR fallback using an AI API** (sends screenshots off the machine, with a key from the environment), UEX-backed inline entry, launchers. | In master (verified ancestor). Its log rules were re-ported to the RSI line as `feat/cargo-log-board` (verified, comments say "ported from feature/cargo-router"). Not in Rust. | Superseded by `feat/cargo-log-board` for the log part. OCR part: owner decision | L (OCR, on top of the board) |
| `feature/crew-party` | 2026-08-28 (merged) | `mission:crew` rule from `<PlayerJoined>` (verified on a 4.7.x corpus, Mar 2026) plus a directory mapping player ids to names. | Master only. Not upstream, not Rust (verified: no `PlayerJoined` anywhere outside master). | Port after a privacy decision (it stores other players' ids and names) | M |
| `feature/stability-session-health` | 2026-09-04 (merged) | `session:disconnect` from **`<Channel Process Disconnection>`**, a superset of the `<Channel Disconnected>` tag that upstream and Rust use. It carries the real crash cause (`cause=30013`). Adds a cause→category map (crash, idle, server, voluntary, ...) and crash uptime from the reason text. Verified on a 4.7.x/4.8.x corpus (rule relies on the default `verified`, no explicit key). The rule captures a player GEID (Global Entity ID). | Master only. Upstream and Rust parse only `<Channel Disconnected>` (verified: `gc-parse` rule `session:disconnect` uses that tag; `Channel Process Disconnection` is found nowhere outside master). | **Port**: better crash signal than the RSI-line heuristic. Drop the GEID field. | M (with ship usage) |
| `feature/parser-audit` | 2026-09-04 (merged) | `scripts/audit.js`: runs every parser rule over your log folder and reports hit counts, zero-hit rules and the top unmatched notification prefixes. Plus backlog docs B-013 to B-018. | Master only; not in Rust (inferred: no audit command found in the crate list). | Port as a local Rust command | S to M |
| `feature/insurance-claims` | 2026-09-07 | `insurance:claim` rule (`CWallet::ProcessClaimToNextStep New Insurance Claim Request`), dedupe by entitlement id, a count and timeline route. `verified:true` across 1,815 lines in 189 files. Qualified by **date range only, not game version**, which falls short of AGENTS.md §6 (verified from the comment). Test data looks real (privacy finding above). | Branch only (1 commit above master). Not upstream, not Rust (verified). | Port, but re-verify with a game version and use placeholder ids | S |
| `feature/ledger` | 2026-09-10 | The ledger in the fork's app layout (`app/server.js`). | Replaced by `feat/ledger` (RSI line, later, hardened), which Rust ported (verified). | Superseded | — |
| `feature/mining-calculator` | 2026-11-25 | Rock-crack calculator (community formula, SC 4.10.1 data), standalone page, data builder script. Contains `feature/ledger` underneath. | **Rust** (verified: `gc-ledger/src/mining.rs` names `47def5c`, same data file). | Ported | done |
| `docs/rsi-handoff` | 2026-11-25 | `HANDOFF-rsi.md`: state of the RSI-line branches, security review notes and a backlog with efforts. | Docs only, not merged anywhere. Its plan (PRs to upstream) was overtaken by the Rust rebuild (inferred). | Docs-only; keep as the reference for the backlog below | — |
| `docs/backlog-reparse-and-taxonomy` | 2026-09-04 (merged) | BACKLOG items B-013 re-parse, B-014 event categories, B-015 audit, B-016 two-line pairing, B-017 rule version tags, B-018 zone names, B-019 quantum. | In master (verified ancestor). | Docs-only | — |
| `docs/backlog-mark-crew-shipped` | 2026-09-03 (merged) | Marks B-011 crew as shipped. | In master. | Docs-only | — |
| `docs/rsi-reverify-2026-09-03` | 2026-09-03 (merged) | Re-check of the upstream survey. | In master. Outdated by `rust/UPSTREAM.md` (inferred). | Docs-only, stale | — |
| `claude/star-citizen-fork-features-he1h1f` | 2026-08-18 (merged) | Planning docs: `UPSTREAM-RSI-STATE.md`, `PORT-ANALYSIS-rsi.md`, `BUILD-PLAN-rsi.md`. | In master (verified ancestor). | Docs-only, stale | — |
| `claude/star-citizen-launcher-d5ygkl` | 2026-07-03 (merged) | `run.bat` / `run.sh` one-click launchers for the fork's app. | In master. Rust has its own installer (verified in PICKUP). | Drop | — |
| `cursor/cloud-env-setup-55c8` | 2026-06-25 | 30 lines of AGENTS.md setup notes for a cloud coding agent. | Branch only, never merged. | Drop | — |

### 2c. Old history (already everywhere)

| Branch | Last commit | What it adds | Where it already lives | Status | Effort |
|---|---|---|---|---|---|
| `feature/fabric-free-m1` | 2026-06-24 | Fabric-free milestone 1 and docs; it is the common root of master and upstream rsi. | Upstream, master and Rust history (verified ancestor of all). | Drop (archive) | — |
| `feature/faction-dimension` | 2026-06-19 | "By faction" analysis panel and slicer. | Same (verified ancestor). The faction classifier is in upstream and in Rust's `gc-parse` helpers (verified). | Drop (archive) | — |
| `feature/analyze-multiselect` | 2026-06-19 | Multi-select filters, month range, pilot compare. | Ancestor of upstream, master and Rust (verified). | Drop (archive) | — |
| `feature/death-and-mission-lifecycle` | 2026-06-19 | Death and mission lifecycle, history backfill. | Same (verified ancestor). | Drop (archive) | — |
| `feature/fabric-0.1.0` | 2025-12-06 | Old Fabric 0.1.0 work. | Same (verified ancestor). Upstream's own `feature/fabric-0.1.0` has moved on to 2026-07-20. | Drop (archive) | — |
| `feature/discord` | 2025-12-05 | Old Discord work. | Same (verified ancestor). Upstream expanded Discord later (`ec6a95d`, in the Rust base). | Drop (archive) | — |


---

## 3. Parser honesty check (AGENTS.md §6)

Rule: a parser rule is `verified:true` only with a real matching log line, and the claim must name a game version.

| Rule (branch) | Verified claim | Meets §6? |
|---|---|---|
| `vehicle:collision` (vehicle-collision, death-report, master) | 236 lines, builds 4.3.0 to 4.8.0, says not confirmed on 4.9.0 | Yes (verified) |
| `cargo:accept`, `cargo:deliver`, `mission:dropoff` (cargo-log-board) | "real corpus + live 4.8.0 logs", no counts | Yes on version, thin on evidence (verified) |
| `session:disconnect` via Channel Process Disconnection (master) | 4.7.x/4.8.x corpus, counts given; relies on the default verified, no explicit key | Mostly; add an explicit `verified` and qualifier in a port (verified) |
| `mission:crew` (master) | 4.7.x corpus, Mar 2026 | Yes (verified) |
| `insurance:claim` (insurance-claims) | 1,815 lines, but date range only | **No game version.** Re-verify before porting (verified) |
| Refueling mission type (master) | "new in 4.8.0" | Classifier, not a rule. Fine (verified) |
| Rust death signals | Build 12660092, one fixture; kill lines ≤ 4.3.0 | Yes (verified in `signals.rs` header) |

Before porting any of these, re-check them on SC 4.10+ logs. The newest version any of them claims is 4.8.0 (verified from comments). That is the step `feature/parser-audit` would make cheap.

---

## 4. Recommended order and options

### How to bring a feature into Rust: the real choice

- **Option A: native Rust "line observer" module (recommended).** This is how deaths, ledger, shards and mining were
  done (verified: `gc_core::LineObserver`, one read of each line, own store under the data folder, own screen,
  loopback-only routes). It does **not** touch `gc-parse`. That matters, because `gc-parse` must match golden files
  generated from upstream's JavaScript, and those may be regenerated only after an *upstream* parser change (verified,
  PICKUP.md). Pro: no golden churn, survives upstream syncs, fast. Con: the web dashboard served by the sidecar does
  not get the feature.
- **Option B: carry the JavaScript in the sidecar.** The Rust app passes unknown routes to the Node sidecar, and the
  sidecar sees the log lines (verified: gc-server passes unknown routes; gc-bridge forwards lines). You would add the
  JS files to the fork's patch series. Con: the patch series is 5 files today. `services/LiveRelay.js` is already
  patched, and passport rewrites it heavily (verified, about 1,500 lines changed). Every feature carried this way
  raises the conflict cost of each upstream sync. There would also be no native screen. **Not recommended** except
  as a stopgap.
- **Option C: add rules to `gc-parse` itself** (for example `vehicle:collision`, the Refueling type,
  Channel Process Disconnection). This needs either the same change in the JS patch series plus a golden regeneration,
  or an explicit "fork-only rules" list exempt from golden comparison. That is a lead decision (inferred: DECISIONS.md
  does not cover it yet). Prefer A unless the event must appear in the main feed.

### Suggested order (still-valuable work only)

1. **Stability and session health + ship usage** (M). Take the *crash signal and cause map* from fork `master`
   (`feature/stability-session-health`): real `cause=30013` crashes. Take the *per-build rollup and ship-usage
   rollup* from `feat/stability-ship-usage`. Build as an observer plus a screen (Option A). Drop the GEID capture.
   Unique value, log-only, local-only.
2. **Insurance claims timeline** (S). Observer, dedupe by claim id, count and timeline, maybe a card on Deaths
   ("claims vs deaths"). Re-verify with a game version first, and never store the entitlement ids in a shareable place.
3. **Collision events + Collisions panel + Refueling mission type** (S). The collision part can reuse the existing
   deaths signal code. Decide Option A or C for the Refueling type, since it changes how missions are labelled
   everywhere.
4. **Parser audit as a Rust command** (S to M), with **rule version tags** (B-017, S). Output stays on the machine.
   Do this before 5 to 7, so every new rule's "verified" claim can be checked on current-build logs.
5. **Ledger follow-ups** (S): keep `itemName`, and port the wiki place-name fallback (the hook exists:
   `set_location_fallback`). From the handoff: Deaths "ship losses" split and the ocean-crash cause (S each, not on
   any branch).
6. **Cargo hauling board** (L). Options:
   - (a) **Log-only board** from `feat/cargo-log-board` (three rules, route builder, UEX reference file). About a week.
   - (b) (a) **plus OCR import** from `feature/cargo-router` (screenshots → contracts). Another week or more.
   - (c) (b) **plus cloud OCR fallback**. This sends screenshots to an outside AI service and needs a key. It costs
     money and data leaves the machine, so it needs your explicit yes.
   Recommended: (a) first. Also check the UEX data's terms before bundling it (inferred risk).
7. **Crew / party** (M) and **op participation** (L): park until you decide whether other players' ids may be
   stored, and whether any log-derived data may be shared with peers or with the Verseview site. That would reverse the
   Rust rule "log-derived data stays local" (verified, DECISIONS Wave 2d notes). The op-participation numbers are
   hour-bucket guesses, labelled `inferred` in the code (verified).
8. **Not worth porting:** quantum travel (already in), the fork mesh (inferred superseded by upstream Fabric through the
   sidecar), launchers, the cloud-setup notes, B-012 "new game session" for the cargo board (only matters if 6 is built).

### Overlap with the passport sync (running separately)

- Passport does not change `functions/parser.js` (verified), so the parser-related ports above do not collide with it.
- Passport rewrites `LiveRelay.js`, `components/Dashboard.js` and the route inventory test (verified). That is another
  reason to avoid Option B until the passport sync has landed.
- Passport's `MarketManager` is a *document* market (Fabric file chunks and payments), not trading. It does not overlap the
  ledger or cargo (verified from its header).

### Safe to archive (recommendation only, delete nothing)

- **Fully contained elsewhere, archive now:** `feature/fabric-free-m1`, `feature/faction-dimension`,
  `feature/analyze-multiselect`, `feature/death-and-mission-lifecycle`, `feature/fabric-0.1.0`, `feature/discord`
  (ancestors of Rust, verified). Also `feature/cargo-router`, `feature/crew-party`, `feature/parser-audit`,
  `feature/stability-session-health`, `docs/backlog-*`, `docs/rsi-reverify-2026-09-03`,
  `claude/star-citizen-fork-features-he1h1f`, `claude/star-citizen-launcher-d5ygkl` (all fully merged into fork
  `master`, verified; `master` keeps the code).
- **Archive after you accept the Rust versions:** `feat/death-report`, `feat/ledger`, `feat/shard-capture`,
  `feature/mining-calculator`.
- **Superseded:** `feature/ledger`, `feature/vehicle-collision-parser` (its rule is inside `feat/death-report` and
  `master`).
- **Drop:** `cursor/cloud-env-setup-55c8`.
- **Keep until ported:** `feat/stability-ship-usage`, `feat/op-participation`, `feat/cargo-log-board`,
  `feature/insurance-claims`, fork `master` (source for stability, crew, audit, collisions panel, Refueling, BACKLOG),
  `docs/rsi-handoff`.
- Archiving alone does **not** remove the personal data noted in section 1 from git history. Removing it would mean
  rewriting history, which is destructive and needs your explicit decision.

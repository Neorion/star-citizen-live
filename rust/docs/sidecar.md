# Sidecar mode (`SC_MODE=sidecar`)

The Rust app keeps every Fabric feature (peer network, `fabric://` sign-in,
identity, chat, groups, wallet, documents) by running the app's own JS relay
as a headless Node process: `SC_MODE=sidecar node scripts/node.js`.
`gc-bridge` starts, supervises, talks to and stops it. The `@fabric/*`
packages are used as pinned in `package.json`; nothing in them is changed.

Background and the full route list: `port-specs/bridge.md`.

## What the mode does

Sidecar mode is the Android local-node mode on a desktop:

- No Game.log reading, no corpus scan. The Rust app reads the log and
  forwards raw lines (`ingest/lines` below).
- JSON register store under `SC_SETTINGS_DIR` (no LevelDB).
- HTTP bound to `127.0.0.1` only, whatever the env or `httpSharedMode` say.
- Settings, peers, presence and the `identity/session` routes are present;
  loopback callers act as the unlocked identity.
- Differences from Android: a per-launch token is required on every request;
  Bitcoin proxy and Document Exchange follow `settings/local.js` and env
  instead of being forced off; Fabric seeds come from `settings/local.js`;
  cumulative history is kept in memory only unless `SC_SIDECAR_HISTORY=1`;
  no `log-cursors.json` is written.
- The Rust app owns history. Before each start it writes its own to
  `<SC_SETTINGS_DIR>/gooncitizen/history.json` and sets that variable, so
  what the sidecar shares is the whole history. After each start, and after a
  crash restart, it also sends the session's newest login, ship and place
  lines.
- The identity is never loaded from `FABRIC_XPRV`, `FABRIC_SEED`, a wallet
  file or `.env`; it arrives only through `POST …/identity/session`.
- Clean shutdown (store flush, Fabric peer closed) on SIGTERM, SIGINT, the
  shutdown route, or stdin EOF when `SC_SIDECAR_WATCH_STDIN=1`.

Electron does not use `scripts/node.js`, and every other mode is unchanged.

## Environment

| Variable | Meaning |
|---|---|
| `SC_MODE=sidecar` | Selects the mode. |
| `SC_SIDECAR_TOKEN` | Required, 16+ characters. Removed from `process.env` after reading. gc-bridge sends 64 hex characters from the OS random source. |
| `PORT` | HTTP port. Unset or `0`: ephemeral (read it from the `listening on` line). gc-bridge passes `0` and reads the port from that line on the child's own stdout; a new port on each restart. |
| `SC_SETTINGS_DIR` | Data directory; the relay nests `gooncitizen/` under it. Keep it apart from the Electron app's (different store format). |
| `SC_REGISTER_DIR` | Optional register store path. |
| `FABRIC_PORT`, `FABRIC_INTERFACE` | Fabric peer listen port (default 7777) and bind address (default all interfaces; `127.0.0.1` = outbound only). |
| `SC_FABRIC=0` | No Fabric peer. |
| `SC_BITCOIN=1`, `SC_BITCOIN_HUB`, `SC_BTC_NETWORK`, `FABRIC_HUB_ADMIN_TOKEN(_FILE)` | Personal Bitcoin proxy (off unless enabled here or in `settings/local.js`). |
| `SC_DOCUMENTS=1` | Document Exchange (off unless enabled here or in `settings/local.js`). |
| `SC_SIDECAR_HISTORY=1` | Load and persist `gooncitizen/history.json` in the data directory. gc-app sets it. |
| `SC_SIDECAR_WATCH_STDIN=1` | Stop when stdin closes (the parent died). gc-bridge sets it and holds the pipe. |
| `SC_SIDECAR_STOP_MS` | Exit anyway if stop takes longer (default 8000). |

The **Files** tab shows only when all of these hold: Advanced mode is on,
Offline Mode is off, the sidecar is running, and Document Exchange is on
(`SC_DOCUMENTS=1` in the environment that starts the app, or
`documents.enable` in `settings/local.js`; restart after changing either).
Settings > General says which one is missing.

## Routes

All under `http://127.0.0.1:<PORT>`. Every request needs
`X-Sidecar-Token: <token>` and must come from loopback, or it gets
`401 {error}` before any other handling (CORS preflight included).

| Route | Body / reply |
|---|---|
| `GET /services/star-citizen/sidecar/health` | `{ok, status, identityLocked, fabricReady, fabricConnected}`; `ok` once the relay has started. |
| `POST /services/star-citizen/sidecar/shutdown` | `202 {ok:true}`, then the process stops cleanly and exits 0. |
| `POST /services/star-citizen/ingest/lines` | `{lines:[string], restart?:true}`, at most 500 lines (else 413), each at most 64 KiB. Each line goes through the relay's own `handleLogChange` (parse, presence detection, uplink queue), as if the relay had tailed the log. `restart:true` emits the session-restart event first. Reply `{type:'IngestLines', data:{accepted, errors}}`. |
| `POST /services/star-citizen/identity/session` | `{xprv, account?, network?}` unlocks (reply `{ok, pubkey}`), `{lock:true}` locks (stops the Fabric peer). Existing Android route. |
| `POST /services/star-citizen/identity/derive` | Makes keys with the app's own Fabric helpers and unlocks nothing. `{create:true}` new identity; `{mnemonic}`, `{seed}` or `{xprv}` restore, each optionally with `{passphrase, account, network}` (Passport v2; the passphrase is ignored with an xprv); reply `{type:'IdentityKeys', data:{mnemonic, xprv, pubkey, id, account, network}}`. `{vault:{passphrase}}` builds a master-seed vault preview, reply `{type:'MasterSeedVault', data:{mnemonic, network, account, identity, wallet, cosigner}}` with public keys only; it is installed by deriving again with `{mnemonic, passphrase, network}`, which gives the same pubkey. Bad input: `400` with a generic message (input is never echoed). The Rust app encrypts the answer itself (gc-screens-identity `keyfile`). |
| `POST /services/star-citizen/identity/sign` | `{kind:'mission.accept', claimId}`: BIP340 Schnorr (tag `Fabric/FederationWitness`, as the register verifies it) by the unlocked identity over the acceptance message the sidecar builds from its own register (`MissionManager.acceptanceMessage`, the bytes Electron's `identity:sign-message` signs). Reply `{type:'IdentitySignature', data:{kind, message, pubkey, signature}}`; the caller sends `{decision:'approve', signatures:{[pubkey]:signature}}` to `…/claims/:id/validate`. No caller-supplied messages (`400`); `409` locked or claim not pending, `404` unknown claim, `403` not an authority of the contract. |

gc-server never forwards `sidecar/shutdown`, `ingest/lines`,
`identity/session` (also at the root), `identity/derive`, `identity/sign` or
any write under `delegation/` (linked signers: pairing, grants, signing
requests; the read-only `GET …/delegation` list is forwarded) from its HTTP
port (`404`): only the Rust app's own
`Remote` reaches them, straight to the sidecar with the token. Since review
finding 4 the same holds for every other route that acts with the
identity's keys: anything under `identity/` (with or without the prefix,
the identity cluster included), the loopback delegate and mailbox
(`/services/delegation…`, `/delegations…`), `/sessions/peer`,
`…/bitcoin/send`, and `…/groups/:id/withdrawals/:hash/signatures` (the
cosigner signature; the withdrawal request and list still pass). It also
refuses paths a WHATWG URL parser would rewrite (dot segments, `%2e`,
backslashes, a leading `//`), so an exact-path check cannot be dodged.

Every other route of `port-specs/bridge.md` section 2 works as in Android
mode, with the token header. From the web port, though, gc-server forwards
only an allowlist (`WEB_ALLOWED` in `crates/gc-server/src/proxy.rs`, about
115 routes): the ones the web dashboard and the overlay page call. Any other
path, including a route upstream adds later, answers `404` until it is
added there and in DECISIONS.md (review finding 4). The Rust screens are not
limited by it: they talk to the sidecar directly.

Sharing still needs consent: without `PUT …/settings/shareLogsGlobal
{value:true}` (or a peer with `shareLogs`) and an unlocked identity, ingested
lines update the relay but nothing is uplinked.

## gc-bridge

- `Sidecar::start(config, on_status)`: finds Node (`config.node`,
  `GC_SIDECAR_NODE`, the bundled `node/node.exe` next to the exe, `PATH`)
  and the app tree (`config.app_dir`, `GC_SIDECAR_APP_DIR`, nearest
  ancestor holding `scripts/node.js` itself or in its `app/` folder, which
  is the installed layout), makes
  the token, spawns at low priority (nice 10; `BELOW_NORMAL_PRIORITY_CLASS`
  and `CREATE_NO_WINDOW` on Windows) with `PORT=0`, and blocks until
  healthy. It sends nothing, not even a health check, until the child
  prints `[STAR-CITIZEN] listening on http://127.0.0.1:<port>/…` on its own
  stdout, and only to that port; the port is forgotten the moment that
  process ends (stdout closes, exit, hang, stop). Only the child writes to
  that pipe, so another program that grabs a port cannot receive the token
  or the key (review finding 3). A background
  thread health-checks it, restarts it with backoff after a crash or a hang,
  and re-sends the identity given to `Sidecar::unlock`. Status goes out as
  `BusMessage::SidecarStatus`.
- `Sidecar::stop()` (also on drop): flushes queued lines, calls the shutdown
  route (SIGTERM on Unix if that fails), kills after `stop_timeout`.
- `SidecarClient`: `health`, `unlock(&IdentityKey)`, `lock`,
  `ingest_lines` (split into batches of 500), `ingest_batch`, `shutdown`,
  `raw`. The key is serialized from a borrowed, zeroizing buffer, sent only
  to loopback, never logged.
- `Sidecar::ingest()` returns an `IngestHandle` for the live tail: lines are
  batched and sent at most every 250 ms, queued while the sidecar is down
  (cap 20 000, oldest dropped).
- gc-server proxies with header `X-Sidecar-Token: Sidecar::token()`
  (stable across restarts) to the port `Sidecar::live_port()` gives at
  each request (`gc_server::SidecarConfig::live_port`); while it gives none
  the request is not forwarded. It drops any incoming `X-Sidecar-Token` and
  `Origin` headers before forwarding.

## Installed layout and self-check

The MSI (`rust/tools/installer/`, CI job `windows-msi`) installs
`gc-app.exe`, `node/node.exe` and `app/` (the JS tree with production
`node_modules`) side by side, so no environment variable is needed.
`gc-app --self-check` reports what was found and starts and stops the
sidecar once (Fabric off, temporary data folder); on Windows redirect its
output (`gc-app.exe --self-check > check.txt`).

## Tests

- JS: `NODE_ENV=test node --test tests/relay/sidecar-mode.test.js` (needs
  `npm ci`; spawns the real boot script on an ephemeral port).
- Rust: `cargo test -p gc-bridge`. The supervisor tests use a fake sidecar
  (`crates/gc-bridge/tests/support/fake_sidecar.js`) and need only Node;
  `real_sidecar_round_trip` also needs `node_modules/@fabric/core` in the
  repo root and skips itself otherwise (or when
  `GC_BRIDGE_SKIP_REAL_SIDECAR` is set). Without Node every test skips.

# Port spec: Fabric bridge (Rust app <-> Node relay sidecar)

Audience: Rust engineer who will not read the JS. Scope: run the existing Node `LiveRelay` as a headless sidecar and talk to it over loopback HTTP. The Rust app does NOT reimplement Fabric.

Citation key (file:line):
- `rsi:` = this repo (upstream feature/rsi; local branch `rust-rebuild`, package.json `node` engine 24.15.0, `rsi:package.json:327-330`).
- `pp:` = the GoonCitizen repo (upstream feature/passport, HEAD dfbe14d, engine node 26.13.0, `pp:package.json:345-348`).
- Route code is identical between branches except where flagged; `pp:` route lines are about +74..+80 vs `rsi:` for the same route.
- `@fabric/core`, `@fabric/http`, `@fabric/hub`, `@fabric/discord` are NOT installed in either tree (no node_modules). Anything that lives inside them (URL parsers, Passport assertion format, Peer wire protocol, real `resolveHttpListenHost`) is marked UNVERIFIED.

---

## 0. Executive summary

- There is NO flag combination that gives "no Game.log, Fabric on, loopback only, usable by a local desktop client" without trade-offs. The closest is `SC_MODE=android` run on a desktop with plain `node scripts/node.js` (it is a local, unsigned, loopback mode; it just also hard-disables Bitcoin proxy and Document Exchange, and enables Android-only helper routes). Recommended for the first Rust milestone.
- `SC_MODE=server` is NOT safe/usable as a local desktop mode: it forces Schnorr/Bearer auth on every request including loopback, requires signed envelopes for chat, and removes the settings/peers/presence routes (section 1.4).
- Minimal missing flags / routes (small JS patches, section 6): (1) a `local` mode (or env overrides in the android settings builder) that keeps `_skipGameLog()` true but lets `settings/local.js` enable `bitcoin` and `documents`; (2) a loopback `POST .../ingest/lines` route so Rust can feed game events into the JS pipeline (nothing today does); (3) on feature/passport, a loopback route wrapping `signInToRelay` so Rust need not reimplement Passport assertion signing; (4) a way to supply `settings.fabricSignApprover` headlessly (pp only).
- Identity key custody is the main design decision: Electron main holds the key and calls `relay.setIdentity()`; a sidecar must be given the key by env or by a loopback route (section 1.5).

---

## 1. Launching the relay headless

### 1.1 Entry point and modes

`scripts/node.js` is the only boot script (identical on both branches except a comment line, `diff` of the two files: only the nvm version in the header comment differs). Mode switch: `rsi:scripts/node.js:229-233`:

| SC_MODE | settings builder | Game.log | HTTP bind | Auth on loopback |
|---|---|---|---|---|
| unset | `relaySettings()` `rsi:scripts/node.js:130-215` | tails + corpus scan | 127.0.0.1 unless env/shared mode | none (unlocked identity acts) |
| `server` | `serverSettings()` `rsi:scripts/node.js:70-124` | skipped | 127.0.0.1 unless `FABRIC_HUB_INTERFACE`/`FABRIC_HTTP_INTERFACE`/`INTERFACE` (`:84-89`) | required for everything |
| `android` | `buildAndroidRelaySettings()` `rsi:functions/androidRelaySettings.js:34-74` | skipped | hard `127.0.0.1` (`:51`) | none |

Game.log skip predicate (both branches): `_skipGameLog() { return mode === 'server' || _isAndroidMode(); }` `rsi:services/LiveRelay.js:4909-4911`, `pp:services/LiveRelay.js:5017-5019`. It is consulted at `rsi:LiveRelay.js:3170` (historical share), `:5268` (`_syncCumulativeHistory` early return), `:5598` (`_touchLogCursor`), `:13847/13887` (`start()` skips `_syncCumulativeHistory`, seed replay and `openLog()`).

Important: setting `logfile: null` in plain relay mode does NOT skip the work. `_syncCumulativeHistory` still runs `logCorpus.discoverCorpusFiles(...)` when `settingsDir` is set (`rsi:LiveRelay.js:5290-5310`, i.e. it scans every install channel, logbackups, `./Gamelogs`, imported dirs). Only `server`/`android` avoid the corpus scan. (Relevant to the startup-lag investigation: android mode removes that cost from the sidecar; the Rust app must own corpus parsing.)

### 1.2 Exact command (recommended: android mode on desktop)

```
# Node 24.15.0 (rsi) or 26.13.0 (pp) must be on PATH; cwd = repo root (needs node_modules from `npm i --allow-git=all`)
SC_MODE=android \
PORT=3041 \
FABRIC_PORT=7777 \
FABRIC_INTERFACE=127.0.0.1 \
SC_SETTINGS_DIR="<DATA>/stores" \
SC_REGISTER_DIR="<DATA>/stores/gooncitizen/register" \
node scripts/node.js
```

Notes per variable:
- `SC_MODE=android`: `rsi:scripts/node.js:231`.
- `PORT`: android builder takes `Number(env.PORT)` only if > 0, else 3041 (`rsi:androidRelaySettings.js:43-45`). Port 0 (ephemeral) is NOT possible in android mode; it falls back to 3041. (Relay/server modes use `process.env.PORT || 3041`, so `PORT=0` works there: `rsi:scripts/node.js:99,157`, and `settings.port` is rewritten to the bound port at `rsi:LiveRelay.js:13830`.) Rust should pick a free port itself and pass it.
- `FABRIC_PORT`: Fabric peer TCP/NOISE listen port, default 7777 (`rsi:androidRelaySettings.js:42,66`; plain modes `rsi:functions/fabricRelayBoot.js:9-17`).
- `FABRIC_INTERFACE` (or `FABRIC_PEER_INTERFACE`): bind address of the Fabric listener. Android builder default `0.0.0.0` (`rsi:androidRelaySettings.js:67`); `FabricNetwork` default `0.0.0.0` (`rsi:services/FabricNetwork.js:400`). Setting `127.0.0.1` makes the node outbound-only: it still dials seeds (`hub.fabric.pub:7777`, `relay.goon.vc:7777`, `rsi:LiveRelay.js:164-167`) but accepts no inbound peers. Leave `0.0.0.0` only if the owner wants to be dialable (also needs `fabricAdvertiseHost`/`FABRIC_PUBLIC_HOST`).
- `SC_SETTINGS_DIR`: parent of `gooncitizen/` (`storeRoot` nests `gooncitizen` unless the basename already is, `rsi:functions/storePaths.js:25-34`). Android builder: `rsi:androidRelaySettings.js:18-24`.
- `SC_REGISTER_DIR`: optional override of the register store path (default `<settingsDir>/register`, `rsi:androidRelaySettings.js:37`, `rsi:storePaths.js:37-39`).
- Do NOT set `FABRIC_HUB_INTERFACE`, `FABRIC_HTTP_INTERFACE`, `INTERFACE`, `SC_HTTP_*` (aliased onto them by `applyGoonCitizenEnvAliases`, `rsi:scripts/node.js:219`): these are HTTP-bind overrides read by `@fabric/http` `resolveHttpListenHost` (real implementation UNVERIFIED; the in-repo fallback gives `settings.httpHost` priority over env, `rsi:functions/httpSharedMode.js:24-45`). Android's explicit `httpHost: '127.0.0.1'` therefore wins in the fallback; confirm against the pinned `@fabric/http` before relying on it.
- `SC_FABRIC=0` turns the Fabric peer off (`rsi:androidRelaySettings.js:64`). Keep unset for this spec.
- Also read: `.env` in the repo root (`loadRepoDotEnv`, `rsi:scripts/node.js:218`, `rsi:functions/fabricEnvIdentity.js:75-77`). Keep it free of `FABRIC_HUB_INTERFACE`.

### 1.3 Ports, readiness, directories

- HTTP: `http://127.0.0.1:<PORT>` base path for the API is `/services/star-citizen` (`rsi:LiveRelay.js:7573,7854`). Many routes also answer without the prefix (`/settings`, `/peers`, `/presence`, `/profile`, `/identity/cluster`, ...).
- Startup log line (parse for readiness/port): `[STAR-CITIZEN] listening on http://<host>:<port>/services/star-citizen (bind <host>)` `rsi:LiveRelay.js:13833`; final `[STAR-CITIZEN] ready (log history + fabric)` `rsi:LiveRelay.js:13920`.
- Readiness probe used by Electron: `GET /` returns 200 (SPA shell, `rsi:main.js:204-215` `waitForHttp`; SPA served `rsi:LiveRelay.js:7624-7649`). Cheaper machine probe: `GET /services/star-citizen` returns `{type:'StarCitizen', data:{status,startedAt,...}}` with no auth on loopback (`rsi:LiveRelay.js:7854-7863`).
- Android mode binds HTTP before opening the store (`listenEarly`, `rsi:LiveRelay.js:13851-13853`); the store opens after. Poll `data.status` until `STARTED` and `GET /settings` `runtime.fabricReady`.
- Fabric: `<FABRIC_PORT>` TCP (default 7777), AMP over NOISE (`rsi:docs/PRODUCTION.md:19`). Peer starts only when an identity is set (`rsi:LiveRelay.js:13889-13896`, `_ensureFabricBody` returns null without `_identity`, `rsi:LiveRelay.js:12446-12447`).
- Data dirs (all under `<SC_SETTINGS_DIR>/gooncitizen/`): `register/` (Fabric Store; JSON files in android mode, LevelDB otherwise: `rsi:LiveRelay.js:431`, `rsi:types/Store.js:57-118`), `history.json`, `log-cursors.json` (`rsi:androidRelaySettings.js:53-54`), peers DB `FabricNetwork.peersDbPath(settingsDir)` (`rsi:LiveRelay.js:12450-12452`). Electron's equivalent is `app.getPath('userData')/stores/gooncitizen` (`rsi:main.js:103,121`). Do not point the sidecar and a running Electron build at the same dir (LevelDB lock vs JSON store formats differ: android mode uses JSON, Electron uses LevelDB; they are not interchangeable).
- Store settings the Rust app should write via `PUT /settings/:name` (`rsi:LiveRelay.js:7945`): `shareLogsGlobal`, `sharePresence`, `presenceVisibility`, `peers`, `uplinkIntervalMs`, etc. (full list: `GET /settings` returns `allowedKeys`, `rsi:LiveRelay.js:7881-7883`). Without `shareLogsGlobal=true` (or per-peer `shareLogs`) the uplink queue stays empty (`_canShareLogs`, `rsi:LiveRelay.js:3134-3139`).

### 1.4 Is SC_MODE=server safe for a local desktop? No.

What `mode === 'server'` changes (`rsi:`): 
- `_enforceRemoteAuth` always true (`rsi:functions/httpRemoteAuth.js:19-23`): every guarded route needs `Authorization: Bearer <token>` even from 127.0.0.1 (`_requireSession`, `rsi:LiveRelay.js:6360-6367`; `_actor` returns null without a session, `:5960-5963`).
- Chat POST requires a Schnorr-signed envelope as the message of record (`rsi:LiveRelay.js:9317-9340`); GET chat requires membership (`enforceMembership: serverMode`, `:9298,9304`); groups/missions visibility filtered to sessions (`:10018-10022`).
- `/settings*`, `/peers*`, `/presence*`, `/profile`, `/fabric/messages*`, `/rsi/*` routes are inside `if (mode !== 'server')` (block opened `rsi:LiveRelay.js:7868`) and return 404/absent. No operator control of share flags.
- Mission officers must be allow-listed (`requireOfficers`, `rsi:LiveRelay.js:440`); empty `SC_OFFICERS` means every officer mutation is denied (`:13876-13880`).
- Hosts `/sessions` site-login store and `/device-links` rendezvous for others (`rsi:LiveRelay.js:7600-7606`, `rsi:functions/fabricSiteLogin.js:25-62`); history flush timer, hub observe, and desktop publisher behaviour are off (`:5243`, `:4938`); `bitcoin.enable:false`, `payouts` unset (`rsi:scripts/node.js:115-122`).
- Passport (pp): in server mode challenges are issued only for the relay's public origins, loopback origins are dropped when a public origin exists (`pp:functions/liveRelayPassport.js:83-88`), and delegation is not set up (`pp:LiveRelay.js:4067`).

What a Rust-friendly local mode would need: loopback requests treated as the unlocked identity (this is the non-server behaviour, `rsi:httpRemoteAuth.js:22-23`), settings routes present, Game.log reading off, Fabric on, `bitcoin`/`documents` configurable. That is exactly `android` minus its two hard-coded disables.

### 1.5 What `SC_MODE=android` changes (cost of using it on desktop)

- Hard-coded in `buildAndroidRelaySettings`: `discord: {enable:false}`, `bitcoin: {enable:false}`, `documents: {enable:false}` (`rsi:androidRelaySettings.js:61,70-71`; identical on pp). It ignores `settings/local.js` entirely (the file is only read by `scripts/node.js` for relay/server builders, `rsi:scripts/node.js:47-52`). Consequence: personal Bitcoin proxy (`/bitcoin/*`) answers 503 "Bitcoin wallet disabled" (`rsi:LiveRelay.js:10266-10268`) and Document Exchange (`/documents*`) answers 503 (`:10364-10366`). Group wallet/ledger payouts stay on (`payouts: {enable:true, ledger:true}` `:69`). THIS IS THE MINIMAL MISSING FLAG for wallet/doc features (see 6.1).
- Enables Android-only routes, all loopback-gated: `POST /identity/session` (`rsi:LiveRelay.js:9067-9087`), local device-link API `/services/star-citizen/device-links/*` (`rsi:fabricDeviceLinkLocalHttp.js:156-165`; rsi only), CORS for `localhost`/`127.0.0.1`/`capacitor://` origins (`rsi:LiveRelay.js:4917-4930`; matching only those; a Tauri/wry webview origin like `http://tauri.localhost` or `tauri://localhost` is NOT allowed: pp rejects it as a foreign write, `pp:httpRemoteAuth.js:42-62`). Call the sidecar from the Rust backend (no `Origin` header), not from a webview.
- Hub observe timer off (`rsi:LiveRelay.js:4938`).
- JSON register store instead of LevelDB (`rsi:LiveRelay.js:431`).
- Delegation approval dialog: pp passes `approve: null` in android mode (`pp:LiveRelay.js:4090-4096`); see 3.3.

### 1.6 Identity: how the sidecar gets its key

Electron main keeps the encrypted identity and calls `relay.setIdentity(identity, {unlockedPubkey})` and `relay.setLocalSigner(fn)` (`rsi:main.js:1107-1128`; pp `:975-990`). A headless sidecar has three ways:
1. Env, read once at boot by `applyFabricEnvConfig(process.env)`: `FABRIC_XPRV` (preferred) > `FABRIC_SEED` > `FABRIC_MNEMONIC` > `~/.fabric/wallet.json` (+`FABRIC_PASSWORD`) > `local/fabric-operator-identity.json` (`rsi:functions/fabricEnvIdentity.js:3-12,137+`; applied `rsi:scripts/node.js:223-236`: `service.setIdentity(identity)` after `start()`). Secret is in the process environment: avoid on shared machines.
2. Loopback route (android mode only): `POST /services/star-citizen/identity/session` (or `/identity/session`) body `{xprv}` rsi: `{xprv, mnemonic?}` (`rsi:LiveRelay.js:9067-9087`); pp: `{xprv, account?, network?}` (`pp:LiveRelay.js:9124-9143`). Reply `{ok:true, pubkey}`; `{lock:true}` locks (calls `setIdentity(null)` which stops Fabric). 403 if not loopback, 404 if not android mode. Recommended: Rust holds the encrypted key (as `functions/identityStore.js` does, password + autolock), unlocks, then posts the xprv here. pp delegation needs `identity.xprv` (`pp:LiveRelay.js:4067`), which `restoreIdentity({xprv})` provides.
3. Not available: an identity API in plain relay mode (the route 404s unless android).

Fabric Peer comes up asynchronously after `setIdentity` (`_fabricTransition` chain `rsi:LiveRelay.js:11038-11056`); poll `GET /settings` `runtime.fabricReady`/`fabricConnected`.

---

## 2. Sidecar HTTP contract (what a Rust client calls)

Conventions (loopback, android mode, both branches unless noted):
- Base `B = http://127.0.0.1:<PORT>/services/star-citizen`. JSON in/out. Success envelope `{ type: '<Name>', data: ... }`; error `{ error: '<msg>' }` with HTTP 4xx/5xx.
- Auth on loopback: none required. `_enforceRemoteAuth` is false so `viewer`/actor = `_authPubkey(req)` (null) falling back to the unlocked `_identity.pubkey` (`rsi:LiveRelay.js:6375-6377,5960-5963`). A Bearer token is only needed for non-loopback callers when `httpSharedMode` is on (`rsi:httpRemoteAuth.js:22`).
- pp extra guards on every request (`pp:LiveRelay.js:7710-7750`): 421 `UNKNOWN_HOST` if `Host` is a DNS name not loopback/IP/known (`isRebindingHost`, `pp:httpRemoteAuth.js:75-86`); 403 `FOREIGN_ORIGIN` for non-GET with an `Origin` that is not `http://localhost|127.0.0.1|[::1]:<port>` (`pp:httpRemoteAuth.js:42-62`) or `Sec-Fetch-Site: cross-site`. A Rust `reqwest`/`hyper` client sending `Host: 127.0.0.1:<port>` and no `Origin` passes.
- Offline mode (`PUT /settings/offlineMode`): write routes return 503 `{code:'OFFLINE'}` (`rsi:LiveRelay.js:2950-2953`).
- There is no WebSocket/SSE: everything is polled (the dashboard polls). Poll cadence suggestion: chat 1-2 s, inbox/missionbroadcasts 5 s, peers/presence 10 s. `GET /feed?limit=` is the unified activity stream (`rsi:LiveRelay.js:7849-7853`).

### 2.1 Chat (`rsi:LiveRelay.js:9289-9540`, pp `+76`)
- `GET B/chat/channels` -> `Collection` of channels visible to viewer (`:9291-9294`).
- `GET B/chat/messages?channel=global|group:<id>|discord:...&since=<iso>&limit=<n=200>` -> `Collection` of `ChatMessage` enriched with delivery state (`:9295-9334`). 403 when not a member.
- `POST B/chat/messages` body `{channel, body, handle?, attachment?|file:{name,mime,contentBase64,size}, purchasePriceSats?}`. Local relay: author = unlocked identity (`:9347-9352`); 401 `Unlock your identity to chat` if locked; sealed/published to Fabric via `_publishChat` when the record's author matches the identity (`:9482-9485`). Reply `{type:'ChatMessage', data}`. `/lookup <query>` as body starts a network lookup race (`:9524-9528`).
- `POST B/chat/messages/:id/pin` (`:9503`), `POST B/chat/messages/:id/receipt` (`:9541`), `GET B/delivery/:id` (`:9555`), `POST B/delivery/:id/receipt` (`:9569`).

### 2.2 Groups (`rsi:LiveRelay.js:9586-9940`, wallet `:10473-10620`)
- `GET B/groups` -> `Collection` of groups (loopback with no viewer returns all `gm.groups`, `:9589-9600`). `POST B/groups` body is the Group definition (`name, visibility, members, threshold, ...`) + optional `creator`; publishes the group contract to Fabric (`:9601-9613`). `GET|PUT B/groups/:id` (`:9695-9711`).
- Sharing/invites: `GET|POST B/groups/:id/share` -> `GroupShare` (opaque `fabric:<hex>` string with TTL fields `ttlMs|expiresAt|expiresInSeconds|expiresInDays`), `POST B/groups/share/ingest` body `{protocolUrl|messageHex|messageBase64}` ingests a pasted/`fabric:` link (handles GroupPublish, GroupOffer, FederationContractInvite and MissionBroadcast: `rsi:LiveRelay.js:13011-13072`), `POST B/groups/:id/invites {inviteePubkey,role,note}`, `POST B/groups/:id/invites/:inviteId/accept|reject` (`:9616-9694`).
- Governance: `POST B/groups/:id/members`, `GET|POST B/groups/:id/proposals`, `POST .../proposals/:pid/votes`, `GET|POST B/groups/:id/applications`, `POST B/group-applications/:id/decision`, `GET B/groups/:id/statechain`, `GET B/groups/:id/fleets`, `GET B/groupaudit` (`:9756-9945`). Local-only groups: `B/local-groups*` (`:9144-9210`). Notes: `B/notes*` (`:9212-9290`).
- Group wallet (cosigner Taproot vault; pp-specific `GroupWallets.js`): `GET B/groups/:id/wallet`, `GET|POST B/groups/:id/withdrawals`, `POST B/groups/:id/withdrawals/:txid/signatures` (pp `:10614,10648`; rsi has the older `witness|finalize` form `:10473-10578`). pp adds cosigner key records (`pp:functions/groupCosigner.js`); `settings.network` default regtest, mainnet withdrawals refused unless allowed (`pp:services/GroupWallets.js:36-45`).

### 2.3 Missions and mission broadcasts (`rsi:LiveRelay.js:10016-10240`)
- `GET|POST B/missions` (create body = mission def + optional `groupId`; creator = actor; mesh publish `publishMissionCreated`), `GET B/missions/:id`.
- Broadcast: `POST B/missions/:id/broadcast` body `{scope:'group'|'public'?, groupId?}` -> `MissionBroadcast` (`:10098-10113`; 403 if not officer, 404 if unknown). Share as opaque link: `GET|POST B/missions/:id/share` -> `MissionShare` (`:10114-10134`).
- Inbound offers: `GET B/missionbroadcasts?pending=0|1` -> `Collection` + `notify` boolean (`:10135-10144`); `POST B/missionbroadcasts/:id/accept|ignore` (accept = an application, `applyToMission`, `:10145-10177`).
- Register flow: `POST B/missions/:id/apply|claim|cancel`, `GET B/missions/:id/applications`, `POST B/applications/:id/decision`, `POST B/claims/:id/validate`, `GET B/applications|claims|validations|audit`, `B/missions/:id/escrow`, `.../payout` (`:10062-10235,10578-10655`).

### 2.4 Notifications and inbox
- App notifications = the register inbox: `GET B/inbox?pending=1&kind=&scope=notifications&missionId=&groupId=` -> `Collection` + `pending` count (`rsi:LiveRelay.js:10178-10198`); `POST B/inbox/:id/dismiss|ignore` (`:10199-10214`). Event hook inside the node: `inbox:item` (`rsi:LiveRelay.js:6327`), no push to HTTP, so poll.
- pp adds inbox rows of kind `DelegationRequest` (linked-signer sign requests): `pp:LiveRelay.js:4112-4115`; answered through 3.3.
- Do not confuse with `GET B/notifications` (in-game notification lines parsed from Game.log, `collections map rsi:LiveRelay.js:9975-9980, parser emit :10752`).
- Desktop toast triggers (Electron `notify:show` IPC, `rsi:main.js:1643`) are the Rust app's own job (use the OS notification API on new inbox/broadcast rows).

### 2.5 Peers, presence, identity
- Peers: `GET B/peers` -> `Collection` with live status (`rsi:LiveRelay.js:8153-8160`); `POST B/peers` body `{address:'host:port' | 'pubkey@host:port', label?, enabled?, shareLogs?, pubkey?}` (`:8161-8193`); `GET|PUT|DELETE B/peers/:id` (`:8723`); `POST B/peers/announce` (`:8194`), `POST B/peers/restore-seeds` (`:8234`). `GET B/network/observe` (`:8714`).
- Presence: `GET|PUT B/presence` (PUT body: any of `sharePresence, presenceVisibility ('private'|'peers'|'groups'|'public'), presenceGroupIds, shipOverrideSlug, locationOverrideSlug, destinationOverrideSlug, presenceAvailability, presenceStatusText`, `rsi:LiveRelay.js:12304-12335`), `PUT B/presence/ship {slug|autodetect:true|clear:true}` (`:8349-8365`, `setShipOverride` `:12347`), `GET B/presence/roster` (`:8366`).
- Identity: `GET B/settings`/`/settings` `runtime.identity` = active pubkey; `GET B/identity/cluster?pubkey=` (linked devices/signers cluster, `:9018-9031`); `POST B/identity/cluster/sync` actions `dial|mesh|publish|crossSign` (`:9032-9066`); rsi-only `POST B/identity/cross-sign` (`:9088`). Profile: `GET B/profile`, `GET B/profiles/:id` (`:8249-8262`).
- Wire log (debug): `GET B/fabric/messages`, `.../decode`, `.../tree`, `POST .../clear|pause|resume` (`:8376-8465`).

### 2.6 Wallet / Bitcoin
- `GET B/wallet` -> `Wallet {mode, network, feeSats, escrows[], bitcoin}` (`rsi:LiveRelay.js:10240-10258`). Works in android mode (payouts ledger).
- Personal Bitcoin (proxy to a local Hub; requires `bitcoin.enable`, else 503): `GET B/bitcoin/status|wallet?xpub=|receive?index=|transactions|utxos|faucet`, `POST B/bitcoin/send|faucet` (`:10263-10360`). Hub admin token from `FABRIC_HUB_ADMIN_TOKEN` or `..._FILE` (`rsi:scripts/node.js:195-200`). Not available in android mode as shipped (1.5).
- Unlocked-key use: `receive` derives from `_identity.xprv` (`:10293-10311`), so the key must be loaded in the sidecar.

### 2.7 Document exchange (requires `documents.enable`, else 503; not available in android mode as shipped)
`GET|POST B/documents` (POST body `{name, mime, contentBase64|filePath(loopback only, build artifacts), publish?, pinToProfile?, clusterSync?, price...}`, `rsi:LiveRelay.js:10368-10408`; `filePath` check `rsi:LiveRelay.js:5086-5093`), `POST B/documents/inventory` (ask peers for inventory), `GET B/documents/offers?documentId=`, `GET B/documents/:id`, `POST .../:id/publish|cluster-sync|purchase|claim` (`:10409-10470`). Files tab: `GET B/files/:id`, `POST B/files/:id/pin|cluster-sync` (`:8569-8612`). pp adds the market layer `B/documents/market`, `.../market/agent` (GET|PUT), `.../market/agent/wants` (POST/DELETE), `.../market/channels` (GET|POST), `.../market/chunks` (`pp:LiveRelay.js:10502-10560`; `pp:services/MarketManager.js`, budget agent funds via Hub proxy, mainnet refused).

### 2.8 Rust-side responsibilities the sidecar does NOT cover
OS `fabric:` handler registration, native dialogs/toasts, overlays, PTT, snapshots (the `SnapshotManager` takes a capture function from Electron, `rsi:main.js:1135+`; in the sidecar there is none, so `snapshots` stay empty unless Rust POSTs image data; UNVERIFIED if any ingest route exists).

---

## 3. Sign-in, protocol URLs, device link, site login

### 3.1 feature/rsi flow (what the user does)
Site login (D-011, `rsi:DECISIONS.md:330-370`):
1. User opens a Fabric-enabled site (e.g. `relay.goon.vc`); the page calls `POST <hub>/sessions {origin}` and shows a button/QR with `protocolUrl = fabric://login?sessionId=<id>&hub=<https origin>`.
2. OS opens the registered `fabric:` handler. Electron registers it with `app.setAsDefaultProtocolClient('fabric')` (`rsi:main.js:660-680`), single instance lock (`:78-95`) forwards argv (`fabric:` arg) and macOS `open-url` (`:896-905`). Handler: `handleFabricProtocolUrl` (`rsi:main.js:741-824`).
3. Parse with `parseFabricLoginUrl` (`rsi:functions/fabricProtocolLogin.js` re-exports `@fabric/http`; output `{ok, sessionId, hubBase}`; exact grammar UNVERIFIED). Fetch `GET <hub>/sessions/<id>` -> `{status:'pending', origin, message, nonce}` with `fabricLoginRequestHeaders(hub)` (`rsi:functions/fabricLoginClient.js:20-50`). Show approval modal (origin + purpose). Identity must be unlocked.
4. On approve: sign the challenge `message` with BIP340 Schnorr using the identity key (`buildFabricIdentitySignedPayload(key, message)` from `@fabric/http` `fabricSiteLoginVerify`, UNVERIFIED shape; per D-011 the posted body is `{signature, pubkeyHex, identity:{id, xpub}}`) and `POST <hub>/sessions/<id>/signatures` (`rsi:fabricLoginClient.js:60-105`). Hub replies `{ok, signer, identity, pubkeyHex}`. The site then gets a Bearer `delegationToken`.
5. Hub allowlist: only allow-listed HTTPS hubs (`rsi:functions/fabricHubAllowlist.js` -> `@fabric/http`); default hub `https://relay.goon.vc` (`rsi:fabricDeviceLinkOffer.js:31`). A non-allow-listed hub is refused (phishing control, `rsi:SECURITY.md:12`).
- LiveRelay itself hosts the site-login contract when it is the public origin: `POST /sessions`, `GET /sessions/:id`, `POST /sessions/:id/signatures` (`rsi:functions/fabricSiteLogin.js:25-62`); token = random 24 bytes hex, TTL 8 h, in-memory `_sessions` (`:10,45-57`; `rsi:LiveRelay.js:34`). Bearer + `POST B/auth` Schnorr login envelope `{pubkey, payload:{intent:'login', ts}, signature}` within 5 min (`rsi:LiveRelay.js:5891-5918,9008-9016`), `DELETE B/auth` revokes.
- Device link (D-013, `rsi:DECISIONS.md:226-262`): `fabric://link?sessionId=<id>&hub=<origin>`. Initiator signs offer `fabric:device-link:1:offer:<nonce>:<initiatorId>:<label>:<origin>`, `POST <hub>/device-links`; responder (scan/open link) signs mutual message `fabric:device-link:1:<nonce>:<initiatorId>:<responderId>:<label>` and `POST .../signatures {role:'responder'}`; initiator countersigns -> `status:'linked'`; each side then publishes `IdentityCrossSign` on Fabric (`fabric:identity-cross-sign:1:<nonce>:<localPubkey>:<peerPubkey>`), cluster valid only when both directions verify. Electron path: `rsi:main.js:840-955,1353-1480`; local loopback API for Android (and the Rust sidecar, android mode): `POST B/device-links/offer {hubBase,label}`, `GET B/device-links/current`, `POST .../tick`, `POST .../cancel`, `GET .../pending?sessionId=&hub=`, `POST .../accept {hubBase, sessionId, nonce, label, initiator}` (`rsi:functions/fabricDeviceLinkLocalHttp.js:169-290`; they call `startDeviceLinkOffer(relay._identity, ...)`, tick every `DEVICE_LINK_TICK_MS`, persist `pendingDeviceLinkOffer` and `linkedDevices` in the store). Requires identity unlocked in the sidecar.
- Persisted: linked devices `settingsStore` key `linkedDevices`, pending offer `pendingDeviceLinkOffer` (`rsi:fabricDeviceLinkLocalHttp.js:36-45,68-74`) in the register store; Bearer sessions in memory only.

### 3.2 feature/passport flow (Passport v2) and what changed
Removed vs rsi: `functions/fabricSiteLogin*.js`, `fabricProtocolLogin.js`, `fabricDeviceLink*.js`, `deviceLinkLifecycle.js`, `identityCrossSign*.js`, `linkedDevices.js`, components `FabricLoginModal`, `SiteLogin`, `LinkedDevices` (`diff <(ls functions)` of the two trees). `POST B/auth`, `DELETE B/auth`, `B/identity/cross-sign`, `/device-links` routes are gone (`comm` of route sets). `fabric://login` and `fabric://link` are no longer parsed: `handleFabricProtocolUrl` only handles opaque `fabric:<hex|b64>` frames: a signer invitation (`delegationInvitationFromUrl`, `pp:functions/qrScanLink.js:55-58`) or group share/mission broadcast (`pp:main.js:731-775`). Protocol registration unchanged (`pp:main.js:696-706`).

Added: `functions/liveRelayPassport.js`, `delegationClient.js`, `delegationRendezvous.js`, `services/GoonDelegation.js`, `components/PassportSignIn.js`, `LinkedSigners.js`, `functions/groupCosigner.js`, `GroupWallets.js`, `MarketManager.js`, `discordPublicChannels.js`, `rsiService.js`, `publisherRelay.js`, `signingTags.js`, `webSealedMaster.js`, `fabricSignApprovalDialog.js`.

End to end (three actors):

A. Browser user signs in to a relay (including the local dashboard in a browser):
 1. User clicks sign-in (`pp:components/PassportSignIn.js:35-62`); `@fabric/http` `probePassport` finds the Fabric Passport browser extension (must be v2: `passport_outdated` otherwise).
 2. Relay issues a challenge: `POST /sessions/challenges` (handled by `createPassportHttp` from `@fabric/http`, mounted first in `_handle`, `pp:LiveRelay.js:7732`; `createLiveRelayPassport` `pp:functions/liveRelayPassport.js:112-141`). Challenges only for pinned origins: `http://127.0.0.1:<port>`, `http://localhost:<port>`, `http://[::1]:<port>`, `https://<FABRIC_PUBLIC_HOST|advertiseHost>`, plus `settings.passport.origins` (`:69-89`); network from `settings.passport.network` or the relay identity's network (`:97-102`).
 3. Passport (extension) signs a `PASSPORT_ASSERTION` itself, or asks a linked GoonCitizen desktop/Hub to sign (via delegation), and the page `POST /sessions {assertion}` -> relay sets HttpOnly cookie `fabric.session` (8 h TTL `RELAY_SESSION_TTL_MS`, in memory, lost on restart: `:45`). `GET|DELETE /sessions/current` read/end it.
 4. Cookie writes are honoured only when `Origin == session.origin` (`requestSession`, `:149-169`). Native clients use Bearer instead.

B. Native app (GoonCitizen desktop/Android, and Rust) signs in to a relay:
 1. `POST <origin>/sessions/challenges` headers `X-Fabric-Native: 1`, `Content-Type: application/json`, NO `Origin`; body `{origin, purpose?}` -> `{challenge:<string>, binding:<string>}` (`pp:functions/fabricLoginClient.js:73-79`).
 2. `readChallenge(challenge)` from `@fabric/core/functions/passport`; verify `challenge.origin === origin` (`:80-82`).
 3. Sign: `signAssertion({challenge, origin, signer:'gooncitizen', network: account.network}, accountKey)` with the key of the identity's account on the challenge's network (`accountFromIdentity`, `:84-96`). Output `.uri` is the assertion string. Algorithm and encoding are in `@fabric/core` (UNVERIFIED; a Rust port would need that source, or call the sidecar, see 6.3).
 4. `POST <origin>/sessions` body `{assertion:<uri>}` header `X-Fabric-Binding: <binding>` -> `{token, session}` (`:98-104`). Keep token in memory; send `Authorization: Bearer <token>`. Electron enforces `assertAllowedFabricHub(origin)` first and only offers this to allow-listed hubs (`pp:main.js:885-899`).
 5. Peer session (Passport v3, optional): `POST /sessions/peer` exchange via `@fabric/http` `passportPeerClient.openPeerSession`, then every request carries `X-Fabric-Request` signed by a session key bound to method, path, body and nonce (`pp:fabricLoginClient.js:119-152`; `pp:main.js:901-935`; relay side `pp:liveRelayPassport.js:181-198`). Needs an `@fabric/http` that has `passportPeer`, otherwise silently off.

C. Linked signers (delegation, replaces device link, `pp:services/GoonDelegation.js:1-35`):
 - Loopback pairing: Passport on this computer talks to the relay's loopback delegate (`this.delegation.delegate.handle(req,res,pathname)` for `/delegations*` and `/services/delegation*`, `pp:LiveRelay.js:7737-7741`). Pairing needs the native approval dialog `settings.fabricSignApprover` (`pp:main.js:205`, dialog `pp:functions/fabricSignApprovalDialog.js:25-47`: shows a 6-digit code, buttons Link signer/Cancel). `scripts/node.js` does not set it, so headless loopback pairing cannot be approved (see 6.4).
 - Remote pairing through a rendezvous Hub (default mailbox `https://relay.goon.vc`, `pp:LiveRelay.js:4097`): `POST B/delegation/invitations {hub}` -> `Pairing` (invitation frame + code), other side `POST B/delegation/invitations/accept {invitation}`, both compare the six-digit code, `POST B/delegation/pairing/confirm {scopes}` (`PAIR_SCOPES = identity, passport, message`, `pp:GoonDelegation.js:37`), `POST B/delegation/pairing/cancel`, `POST B/delegation/grants/:id/revoke`, `POST B/delegation/signers/:id/unlink`, `GET B/delegation` -> `LinkedSigners {signers, grants, pending}` (`pp:LiveRelay.js:9146-9192`). Needs identity with xprv, not server mode (`:4067`); 503 `Unlock your identity to manage linked signers` otherwise.
 - Signing requests from a linked signer never auto-sign: they land as inbox rows `DelegationRequest` and show a desktop toast (`pp:GoonDelegation.js:15-19`, `pp:LiveRelay.js:4112-4115`); the user answers `POST B/delegation/requests/:hash/sign|decline` (`:9172-9175`, `answerDelegationRequest`).
 - Mutual `identity` grants make one actor and gossip as `DelegationShare` (`pp:GoonDelegation.js:19-22`).
 - Where `fabric:` URLs go now (`pp:main.js:731-775`): delegation invitation -> UI "Linked signers" page; group share / MissionBroadcast -> `POST B/groups/share/ingest {protocolUrl}`.

Branch differences to design around (summary):
| Concern | rsi | pp |
|---|---|---|
| Native sign-in to relay | `fabric://login` + `/sessions/:id/signatures` client-signed | Passport v2 `/sessions/challenges` + `/sessions` + Bearer |
| Remote Bearer for scripts | `POST B/auth` Schnorr envelope | none; Passport Bearer or peer session |
| Second device | `fabric://link` device-link + IdentityCrossSign | delegation invitation/pairing, `DelegationShare` |
| Local relay HTTP guards | none beyond loopback | `isRebindingHost` 421, `isForeignBrowserWrite` 403 |
| Group wallets / market | `payouts` ledger + escrow | `GroupWallets` cosigner vault + `MarketManager` |
| Node | 24.15.0 | 26.13.0 |

---

## 4. Feeding game events from Rust to Fabric

### 4.1 What the JS node does today (both branches)
1. Game.log lines go through `handleLogChange(line)` (`rsi:LiveRelay.js:10651`, pp `:10755`): `parseLine` -> updates `_lastLogEventAt`, `_detectedShip`, `_detectedLocation/Destination` (`_updateDetectedShipFromEvent` `:11988-12000`, `_updateDetectedPlacesFromEvent` `:12011-12020`), session collections, cumulative `history` (when `_historyApplyLive`, `:10790`) and emits events: `kill`, `player:death`, `player:incap`, `vehicle:destroy`, `mission:event`, `quantum`, `crimestat`, `player:join`, `notification` (`:10665-10755`).
2. `_startFabricFlush()` (called from `_ensureFabricBody`, `rsi:LiveRelay.js:12512`) wires those emitters into `_uplinkQueue` ONLY when `_canShareLogs()` (`:12622-12641`; consent = `shareLogsGlobal` or any enabled peer with `shareLogs:true`, `:3134-3139`; also requires an identity and not offline). Queue cap 5000 (`:12629`).
3. One `setInterval` at `settings.uplink.intervalMs` (5000 ms, `rsi:scripts/node.js:174`, `rsi:androidRelaySettings.js:62`; Store key `uplinkIntervalMs` `rsi:LiveRelay.js:2733`) runs three things (`:12644-12648`):
   - `_flushUplink`: if the Fabric peer is ready and has >=1 connection, `splice(0,200)` events and `fabricNetwork.publishEventBatch(events, iso, opts)` (message type `SCEventBatch`); on error the batch is re-queued (`:13783-13815`).
   - `_maybePublishGameState`: `GameStateSnapshot` (cumulative history digest) at most every `gameStatePublishIntervalMs` (default 60 s, `:12663`) and only if history has missions or deaths (`:12667`); optional Hub sidechain submit if `FABRIC_HUB_SIDECHAIN_SYNC=1` (`:12677-12720`).
   - `_maybePublishPresence`: `PeerPresence` (ship, location, destination, availability, status text, online) at most every `presencePublishIntervalMs` (default 60 s, `:12724-12735`), only if `sharePresence` and the visibility is not `private` (`publishPresence` `:12366-12420`, builds from the `_detected*`/override fields `:12026-12042`).
   So "every 5 s" is the tick; effective cadence is batch 5 s, snapshot 60 s, presence 60 s.
4. Chat and mission broadcasts publish immediately and ignore this queue (`:12623` comment).

### 4.2 Routes that exist and why they are not enough
- `POST B/events` signed envelope `{pubkey, payload:{events:[{collection,data}]}, signature}` (`rsi:LiveRelay.js:9947-9972`). Disabled unless `SC_HTTP_INGEST=1` env or `ingest.httpEnable` (`:271-279`; android builder sets false). Calls `_ingestEvent(source=envelope.pubkey, ...)` (`:5971-5996`) which stores rows tagged with `source`, folds into history (`_foldIngestedGameplay`) but only emits `'kill'`; so only kills reach the uplink, and deaths/missionlog/etc. never reach the queue; presence ship/location is not updated. Also forces the Rust app to Schnorr-sign envelopes with the identity key. Legacy ("transitional hubs"); wrong tool.
- `POST B/<collection>` (`activities, players, vehicles, kills`): local unsigned writes straight into `state` (`rsi:LiveRelay.js:9976-10013`); only `kills` emits (queue); `players` goes through `recordPlayer`. No history fold, no presence.
- `PUT B/presence/ship {slug}` and `PUT B/presence {locationOverrideSlug, destinationOverrideSlug,...}`: overrides by slug (`setShipOverride` `:12347-12362`); usable for presence only, publish happens immediately when `sharePresence`.
- `POST B/corpus/sync|import` (`:7707-7772`): reads files from disk; not a feed.

### 4.3 What the sidecar needs (missing route) - recommended design
Add (see 6.2) a loopback-only, non-server-mode route:
```
POST /services/star-citizen/ingest/lines
body   { "lines": ["<raw Game.log line>", ...] }      // <= 500 lines/request
reply  { "type": "IngestLines", "data": { "accepted": n } }
impl   for each line: try { this.handleLogChange(line) } catch -> count error
guard  isLoopbackRequest(req) && !_enforceRemoteAuth(req) && !_offlineMode
```
Why this is the cheapest correct feed: everything downstream (history, presence detection, event emitters, uplink queue, snapshot/presence publish, consent gates, 5 s flush) already runs inside `handleLogChange`. Rust still parses (the Rust app needs its own UI state), then forwards the raw line it already read. No parity risk between two parsers for Fabric payloads because the JS parser produces the on-wire events; any Rust/JS parser divergence only affects the dashboard, not the mesh. Cost: JS parse CPU per line (the log burst on game start is the heavy part; batch lines, send at most every 250 ms).

Alternative if Rust must be the sole parser (structured events):
```
POST /services/star-citizen/ingest/events
body   { "events": [ { "kind": "player:death" | "kill" | "vehicle:destroy" | "mission:event" | "quantum" | "crimestat" | "player:join" | "player:incap",
                       "data": { ...same fields the JS parser emits... } } ] }
impl   emit(kind, data) on the relay + set _lastLogEventAt / _detectedShip / _detectedLocation
```
This needs the exact event field schemas from `functions/parser.js` (the `parse.md` port spec owns them) and must call `_updateDetectedShipFromEvent`/`_updateDetectedPlacesFromEvent` equivalents. Higher parity risk; not recommended for v1.

Rust-side obligations either way:
1. After unlock: `PUT B/settings/shareLogsGlobal {value:true}` (or per-peer `shareLogs`) only with explicit user consent; `PUT B/presence {sharePresence:true, presenceVisibility:'groups'|...}` per UI.
2. Send session boundary events: JS emits `session:restart` on log rotation (`rsi:LiveRelay.js:10896`). Rust should add `POST .../ingest/session {event:'restart'}` or let the route accept a `{restart:true}` flag (not present today).
3. Do not double-feed: never leave `logfile` set on the sidecar (android mode has none).
4. Backpressure: queue is capped at 5000 and drops oldest (`:12629`); flush max 200 per 5 s tick = 40 events/s sustained. A burst at game start can exceed it: batch and dedupe (ids are content hashes, `idFor(entry)` `:10653`; re-delivery is idempotent on peers).

---

## 5. Process lifecycle for Rust

- Spawn: `node scripts/node.js` with the env above, `cwd` = repo root bundled with the installer (the JS needs the whole tree + node_modules, including git-installed `@fabric/*`). Electron-as-Node is possible but Electron main sets `ELECTRON_RUN_AS_NODE` problems are noted at `rsi:main.js:8-15`; use a bundled Node binary of the engine version instead.
- Stop: SIGTERM -> there is no explicit signal handler in `scripts/node.js` (`rsi:scripts/node.js:240-243` only handles startup failure); `LiveRelay.stop()` flushes history and closes the store and Fabric peer (`rsi:LiveRelay.js:13927-13962`) but is called only by Electron. Add `process.on('SIGTERM'|'SIGINT')` -> `service.stop()` (see 6.5) or the JSON store and history.json flush may be lost. Rust must give it time (3-5 s) before kill.
- Single instance: both Electron and sidecar default to port 3041 and Fabric 7777. If the existing Electron app is installed, pick other ports and a separate data dir.
- Crash/restart policy: restart with backoff; after restart re-POST identity (state is memory-only: identity, Bearer sessions, uplink queue, Passport sessions).
- Logs: stdout lines prefixed `[STAR-CITIZEN]`; errors on stderr; benign noise filtered via `warning` events (`rsi:LiveRelay.js:12471`).

---

## 6. Patches needed in JS (smallest set) and open flags

1. **Local sidecar mode** (`SC_MODE=local` or android overrides). In `buildAndroidRelaySettings` (`rsi:functions/androidRelaySettings.js:61,70-71`) replace hard-coded `bitcoin/documents` with `Object.assign({enable:false}, localSettings.bitcoin/documents)` or env (`SC_BITCOIN_HUB`, `SC_DOCUMENTS=1`), and take the Fabric `peers` list from `settings/local.js` (`fabricPeerSeeds`) like `rsi:scripts/node.js:181`. Needed for the wallet and document-exchange features.
2. **Event ingest route** as in 4.3 (`ingest/lines`), local modes only, loopback only.
3. **Relay sign-in route (pp)**: `POST B/relay-session {origin}` loopback-only -> `signInToRelay(this._identity, origin)` returning `{token, session}`; keeps Passport assertion crypto in JS. Must apply `assertAllowedFabricHub(origin)` like `pp:main.js:887-891`. Without it Rust must implement `@fabric/core/functions/passport` `signAssertion` (UNVERIFIED format).
4. **Approver (pp)**: `scripts/node.js` never passes `settings.fabricSignApprover`; add an env/HTTP-callback approver (e.g. `POST B/delegation/pairing/approve` or an out-of-band file the Rust UI answers) or Passport loopback pairing is impossible headless. In android mode pp sets `approve:null` for delegation (`pp:LiveRelay.js:4096`); behaviour with null approver is UNVERIFIED (inside `@fabric/http` `fabricDelegate`).
5. **Signal handling** in `scripts/node.js` (SIGTERM/SIGINT -> `service.stop()`), and a `GET B/health` that also returns `{identityLocked, fabricReady, fabricConnected}` (today scrape `GET /settings` runtime).
6. **Session boundary**: expose a `session:restart` trigger via the ingest route.

---

## 7. Risks

1. **Git-pinned Fabric dependencies.** `package.json` pins by branch, not commit: `github:FabricLabs/fabric#feature/rsi`, `fabric-discord#feature/rsi`, `fabric-http#feature/rsi`, `hub.fabric.pub#feature/rsi` (`rsi:package.json:109-112`). Reproducibility comes only from `package-lock.json`: rsi commits `fabric 83eeda79...`, `fabric-discord b8a7b6c2...`, `fabric-http 163eb958...`, `hub.fabric.pub 08e490e8...` (`rsi:package-lock.json:2877-2879,3062-3064,3077-3079,3446-3448`); pp commits `fabric 85596479...`, `fabric-discord de8f0467...`, `fabric-http 37f5c62d...`, `hub.fabric.pub 565fbb29...` (`pp:package-lock.json:2869-2871,2927-2929,2945-2947,3040-3042`). Install needs git (+ssh URLs, `npm i --allow-git=all`, script `report:install` in `rsi:package.json`), network and GitHub access at build time; the installer must ship a pre-resolved `node_modules`. The spec's UNVERIFIED items (URL grammar, Passport assertion, delegate behaviour, `resolveHttpListenHost`) live there: before coding, vendor/read those four repos at the locked commits.
2. **Node version.** rsi engine `24.15.0` (exact), pp `26.13.0`; `npm>=12`. One bundled Node per branch; LevelDB/native modules (`classic-level@3.0.0` allowed in `onlyBuiltDependencies`, `rsi:package.json:333`) must be built for that ABI. Android mode avoids LevelDB (JSON store), a side benefit for a sidecar.
3. **Memory/CPU.** Unmeasured. Known contributors: history.json + in-memory history (`_flushHistory`, 5000-event queue), Fabric peer buffers, `GameStateSnapshot` build, `WebRTC` hubs, optional Discord bot. android mode drops corpus scan, Discord, hub observe. Measure RSS at idle and after a game session before shipping; consider `node --max-old-space-size=512`.
4. **Security surface.** Loopback = full authority as the unlocked identity (no token). Any local process can read `/chat/messages`, post chat, withdraw group funds (cosigner approvals still gate on pp). Mitigations: bind 127.0.0.1 only (verify with `ss -ltn`), `FABRIC_INTERFACE=127.0.0.1` if no inbound wanted, add a per-launch random token check in the sidecar (needs patch), never set `httpSharedMode`. pp's Host/Origin checks protect only against browsers, not local processes.
5. **Key handling.** xprv crosses the process boundary (env or HTTP). Prefer HTTP to loopback after spawn; zeroize in Rust; do not log. Sidecar keeps the xprv in memory until `lock`/exit.
6. **`fabric:` scheme contention.** OS default handler can be Fabric Hub desktop, the Electron app, or Passport (`rsi:DECISIONS.md` D-011 consequences). Rust must register and cope with losing the registration.
7. **When Eric updates.** Breaking changes seen between rsi and pp inside one release train: auth model (Bearer `/auth` -> Passport), device link -> delegation, HTTP guards (421/403), engine bump 24.15 -> 26.13, new modules (GroupWallets/MarketManager), payload defaults (`defaultPriceSats` 25 -> 716 `pp:settings/example.js`), peers seeds (`hub.goon.vc:7777` added in pp). Contain it: (a) keep the Rust client behind a trait with `rsi` and `pp` implementations selected by a probe (`GET /sessions/current` or `OPTIONS /` / `GET /settings` `runtime.mode`; the absence of `/auth` and presence of `/sessions/challenges` tells pp); (b) pin the sidecar tree by commit (lockfile hash) and bump deliberately; (c) contract tests that start the pinned sidecar and replay the calls in section 2; (d) subscribe to the `SCEventBatch`/`GameStateSnapshot` payload shape (owned by `@fabric/core` + `LiveRelay`, not documented outside code) with a golden-file test; (e) treat `API.md`/`API-SURFACES.md` as hints only (generated, may lag).
8. **Wire compatibility is not guaranteed across branches**: rsi and pp peers share one mesh but pp changes group-wallet, delegation and market message types (`CONTRACT_MESSAGE` under federation id). Run the sidecar from the branch the owner's group uses.
9. **Offline/privacy.** Chat/log traffic is signed plaintext at relays (`rsi:docs/THREAT-MODEL.md`, D-010). The Rust UI must surface `shareLogsGlobal`/`sharePresence` consent clearly; defaults are off (`rsi:LiveRelay.js:362`).

---

## 8. Open questions for the owner
1. Which branch is the Rust app's baseline sidecar: feature/rsi (Node 24.15) or feature/passport (Node 26.13)? Passport changes the sign-in contract.
2. OK to patch the JS (local mode, ingest route, relay sign-in route, signal handling) in a fork, or must the sidecar be unmodified upstream?
3. Do wallet (personal Bitcoin) and Document Exchange need to ship in v1? They require the local-mode patch.
4. Who holds the identity key: Rust (recommended) or the sidecar via `~/.fabric/wallet.json`/env?
5. Should the sidecar be dialable (open Fabric 7777 inbound) or outbound-only on loopback?
6. Can Rust and the existing Electron app run side by side (separate ports and data dir), or does Rust replace it?
7. Can someone supply the four `@fabric/*` repos at the locked commits so the UNVERIFIED items can be closed?

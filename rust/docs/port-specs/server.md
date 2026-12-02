# gc-server — compatibility HTTP API port spec

Source: this repo @ upstream `feature/rsi` b9c88e6. All cites are `file:line` relative to that tree. `LL` = `services/LiveRelay.js`.
Goal: the existing React dashboard (served as `assets/index.html`) must keep working unmodified against a Rust `gc-server`. Everything below is what the SPA actually calls; the JS never reads this doc.

## 0. Ground rules the Rust server must reproduce

- **Listener.** Electron main picks port `process.env.PORT || settings.http.port || settings.port || 3041`, then tries `+1`, `+2`, then `0` (main.js:93 `servicePort`, main.js:587 `candidates`). Bind host: `127.0.0.1` unless `httpHost`/env `FABRIC_HUB_INTERFACE|INTERFACE|FABRIC_HTTP_INTERFACE` set, `SC_MODE=server` or `httpSharedMode` setting => `0.0.0.0` (functions/httpSharedMode.js:36-50, LL:2903-2912). Rust default: 127.0.0.1:3041, same fallback ports.
- **Single dispatcher.** `LL:7576 _handle`. Order: (1) Fabric site-login `/sessions*` (functions/fabricSiteLogin.js:12), (2) `/device-links*` (functions/fabricDeviceLinkRelay.js, fabricDeviceLinkLocalHttp.js), (3) peering discovery (functions/liveRelayPeeringHttp.js), (4) map static assets (functions/mapStaticAssets.js), (5) SPA HTML (LL:7623-7653), (6) overlay HTML, (7) JSON routes, (8) fallthrough `404 {error:'Not found', path}` (LL:10642), exceptions `500 {error: e.message}` (LL:10644).
- **Response framing.** `send(code,obj)` = `Content-Type: application/json`, body `JSON.stringify(obj,null,2)` (LL:7591-7594). Most list endpoints: `{type:'Collection', data:[...]}`; typed singletons `{type:'<Name>', data:{...}}`; errors `{error:string}` (some add `code`). Keep the `type` strings verbatim; SPA does not switch on them everywhere but a few tests do.
- **No SSE / WebSocket exists in this tree.** `grep event-stream` finds nothing in LiveRelay/components. The "SSE" in the Rust brief is a *new* facility; the SPA polls (monitor every 2 s). Implement `GET /services/star-citizen/events/stream` (new, additive) only if the Rust UI wants push; the web dashboard ignores it.
- **Auth model (`_requireSession`, LL:6360).** If `_enforceRemoteAuth(req)` (mode `server`, OR `httpSharedMode` AND peer is non-loopback; functions/httpRemoteAuth.js:15-20) and no valid `Authorization: Bearer <token>` => `401 {error:'Authentication required (POST …/auth with a signed login envelope)'}`. Otherwise (loopback desktop) every request is treated as the unlocked operator: **no auth at all**. Bearer TTL 8 h (`BEARER_TTL_MS`, LL:34); table capped 5000 (LL:5922 `_login` at 5903). `isLoopbackRequest` = remoteAddress in {127.0.0.1, ::1, ::ffff:127.0.0.1} (functions/isLoopbackRequest.js:10-14).
- **CORS.** Only in `settings.mode==='android'`: allow Origin `localhost|127.0.0.1|capacitor://` with credentials (LL:4918-4936); `OPTIONS` => 204 (LL:7598). Desktop mode emits **no CORS headers** (same-origin SPA).
- **Request body.** JSON, no size cap (`body()` LL:7603-7607 buffers whole stream, `JSON.parse` — a bad body throws => 500). Rust: add a cap (suggest 4 MiB; `/documents` and `/chat/messages` attachments can be large — see documents bytes) and return 400 on parse error.
- **Settings gate.** Block starting at LL:7870 (`if (this.settings.mode !== 'server')`) wraps all "desktop-only" routes (settings, peers, presence, fabric/messages, discord catalog, search, files, loginfo/logslice/reparse, locations, ships, fleets, snapshots). In Rust gc-server these are always on (no hosted mode in v1), so the gate is moot; keep `mode: 'relay'` in `/settings` runtime.

### Loopback / Origin-check gap (security finding — fix in Rust, do not port bug-for-bug)

1. **No Origin/Host validation anywhere in `_handle`.** The only `headers.origin` read is the Android CORS allow-list (LL:4920). `grep -n "headers.origin\|headers.host\|sec-fetch\|csrf"` over services/functions/main.js finds only device-link checks (functions/fabricDeviceLinkRelay.js:135, which covers `/device-links` only).
2. On loopback, `_enforceRemoteAuth` is false => **all mutating routes run as the unlocked operator with zero credentials**: `PUT /settings/:name` (incl. `logfile`, `peers`, `openAtLogin`, `shareLogsGlobal`, `groupOverlay`), `POST /corpus/import|remove` (arbitrary dirs/files), `GET /fs?path=` (arbitrary directory listing, LL:7773), `GET /logslice`, `POST /fleets`, `DELETE /snapshots`, `POST /chat/messages` (signs as operator), `POST /bitcoin/send`, `PUT /settings/discord/secrets`, `POST /missions/:id/payout`.
3. A browser page on any origin can therefore `fetch('http://127.0.0.1:3041/...')` (simple-request POST with `text/plain` body is enough because the server ignores Content-Type) and **DNS-rebinding** works because Host is never checked.
4. Rust requirements: (a) reject requests whose `Host` is not `127.0.0.1:<port>|localhost:<port>|[::1]:<port>`; (b) for non-GET/HEAD require `Origin` absent (native clients) or equal to the server's own origin; reject `Sec-Fetch-Site: cross-site`; (c) require `Content-Type: application/json` on POST/PUT/PATCH/DELETE with body; (d) mint a random per-launch token injected into the served `index.html` (e.g. `<meta name=gc-token>` plus the SPA's fetch wrapper) — optional hardening that needs a small SPA shim; (e) keep Android-style CORS off. Document any SPA breakage from (d).
5. `POST /identity/session` (Android-only) accepts xprv/mnemonic on loopback (functions/androidIdentityBridge.js; docs/API-SURFACES.md "Obvious security residuals"). Do not implement.

## 1. Subsystem legend and the L / F split

| Tag | Meaning |
|---|---|
| **L** | "local": Rust implements natively in v1 (game-log parse, local store, catalogs, settings, snapshots, RSI scrape). |
| **F** | "Fabric-backed": needs the Fabric Peer / identity / mesh / Hub / Discord bot / Bitcoin Hub. Rust `gc-server` **proxies verbatim** to the Node sidecar (same path, method, body, headers incl. Authorization) and returns its response unchanged; when the sidecar is down return `503 {error:'fabric sidecar unavailable', code:'FABRIC_DOWN'}`. |
| subsystem | `log` = Game.log parse/state; `store` = local Fabric Store collection (rewrite as SQLite/JSON in Rust); `fabric`; `discord`; `wallet` (Bitcoin via Hub HTTP proxy); `rsi` = outbound scrape of robertsspaceindustries.com. |

Degradation contract for **L routes that embed F data** (so the dashboard still renders with sidecar off): `/monitor.feed.items` omit chat/broadcast/inbox items; `/monitor.sharing.*` = false/[]; `/settings.runtime` Fabric fields = defaults (`fabricConnected:0`, `fabricReady:false`, `identity:null`, `localProfile` default, `bitcoin:{enable:false}`, `documents:{enable:false}`, `discord:{enable:false}`); `/overlay/primary-group` (F) falls back to `{groupId:null,name:null,members:[],overlayEnabled:<setting>,voice:{joined:false,...}}` per LL:12185.

## 2. Route table

Prefix `P` = `/services/star-citizen`. "alias /" = also mounted at HTTP root (e.g. `/peers` ≡ `P/peers`) — Rust must serve both because the SPA calls `fetch('/settings')`, `fetch('/profile')`, `fetch('/peers')` at root. Auth column: `S` = `_requireSession` (401 only in hosted/LAN-shared; loopback open), `—` none.

### 2.1 Static / probes

| # | Method | Path | Purpose | Subsystem | Auth | L/F | Src |
|---|---|---|---|---|---|---|---|
| 1 | GET | `/`, `P/ui`, `/groups`, `/groups/:id`, `/profiles`, `/profiles/:id`, `/missions`, `/missions/:id`, `/collections`, `/collections/:kind/:id`, `/files`, `/files/:id`, `/locations`, `/locations/:slug` (not `map`/`reports`), `/wallet/construct[/]` | Serve SPA shell `assets/index.html` (text/html; cached by mtime; fallback `<h1>GoonCitizen</h1>…` if missing). Note `GET /sessions` with non-JSON Accept also serves it. | store | — | L | LL:7623-7653 |
| 2 | GET | `/overlay`, `/overlay.html` | Overlay HUD HTML (`assets/overlay.html`, 369 lines); 404 text `overlay missing` | log | — | L | LL:7655-7664 |
| 3 | GET | `/assets/map/manifest.json`, `/assets/map/tiles/*.png`, `/assets/scripts/universe-explorer.js` | Allow-listed map tiles + lazy Three.js bundle | store | — | L | LL:7618 (functions/mapStaticAssets.js) |
| 4 | OPTIONS | `/` | ARC (application resource contract) | fabric | — | F | functions/liveRelayPeeringHttp.js |
| 5 | GET/HEAD/OPTIONS | `/services/peering`, `/services/peering/attestation` | `PeeringCapability` + signed `OracleAttestation`. **The SPA uses this as its liveness probe** (components/Dashboard.js:803 → `classifyLiveRelayProbe`). Rust stub must return JSON with `kind:'PeeringCapability'` or `endpoints.starCitizen`; else SPA falls back to `GET P/ships` (needs `data` array) and otherwise flips to "static" mode (everything hidden). | fabric | — | F (stub L) | LL:7615; functions/goonCitizenClientEnvironment.js:30-37 |

### 2.2 Game-log / local state (v1 core)

| # | Method | Path | Purpose | Sub | Auth | L/F | Src |
|---|---|---|---|---|---|---|---|
| 6 | GET | `P` | Compact `StarCitizen` status `{type,data:{status,startedAt,channel,session,sessions(count),activities,players,logins,vehicles,kills,incaps,deaths,missionlog,missionStats,logs,missions}}` | log | — | L | LL:7854 |
| 7 | GET | `P/monitor?limit=` | **Dashboard poll (2 s)** — see §3 | log | S | L | LL:7804 |
| 8 | GET | `P/feed?limit=` (default 400, max 2000) | `{type:'LiveFeed', items, categories, sources}` | log | S | L (chat parts F) | LL:7849 |
| 9 | GET | `P/rules` | Parser regex table `{type:'Collection',data:[{id:'rule-N',kind,tag,pattern,flags,verified}]}`; SPA fetches once on mount (Dashboard.js:1370). Rust must emit **JS-regex-compatible** `pattern`/`flags` strings (the browser compiles them with `new RegExp`) — see `functions/parser.js` RULES (506 lines) | log | — | L | LL:7672 |
| 10 | GET | `P/missiongroups` | Missions grouped by MissionId (objectives joined) `{type:'Collection',data:[MissionGroup]}` (shape = §3 `missions[]`) | log | S | L | LL:7686 |
| 11 | GET | `P/combat` | Combat progress inferred from objectives `{type:'Collection',data:[...]}` | log | S | L | LL:7691 |
| 12 | GET | `P/analytics` | Compact merged cumulative dataset (history.json + live) for Analyze/heatmap; shape `{type:'Analytics',generatedAt,cumulative:true,availableMonths:[ym desc],players,missions[≤20000],deaths[≤20000],sessions,quantum[≤20000],incap[≤20000],crimestat[≤20000],heatcells:[{ym,d,h,n}],counts(cumulativeCounts),corpus,sources{fileCount,importedDirs,importedFiles,pendingFiles},ownerPubkey}` (LL:5669-5691; cache ANALYTICS_CACHE_MS=4000, LL:107). SPA validates `Array.isArray(j.missions)` (Dashboard.js:107). Polled 15 s | log | S | L | LL:7698; `_analyticsDataset`; functions/cumulativeHistory.js |
| 13 | GET | `P/corpus` | `LogCorpus` summary `{type:'LogCorpus',fileCount,pendingFiles,totalSize,consumedBytes,liveLogfile,ownerPubkey,lastSyncAt,historyCounts{missions,deaths,sessions,players,files,lines},files:[{path,channel,role:'live\|backup\|corpus',exists,size,mtime,cursorSize,synced,pending}],importedDirs,importedFiles}` | log | S | L | LL:7703, 5506; functions/logCorpus.js:156-216 |
| 14 | POST | `P/corpus/sync` | Re-scan + fold all logs into history; returns `{type:'LogCorpusSync',result,corpus}` (400 in server mode) | log | auth* | L | LL:7707 |
| 15 | POST | `P/corpus/import` | body `{dirs?[],files?[],dir?,file?,sync?}` → add to corpus lists (persist `corpusDirs`/`corpusFiles`) | log | auth* | L | LL:7718 |
| 16 | POST | `P/corpus/remove` | body `{dirs?,files?}` → remove from lists; `{type:'LogCorpusRemove',removedDirs,removedFiles,…}` | log | auth* | L | LL:7742 |
| 17 | GET | `P/fs?path=` | Read-only directory listing for LogBrowser (components/LogBrowser.js:135) — **arbitrary path read; restrict in Rust to dirs under user home / SC install roots** | log | S | L | LL:7773; functions/fsBrowser.js |
| 18 | GET | `P/activity-tree` | Fabric-Tree of history leaves | log | S | L | LL:7782 |
| 19 | POST | `P/activity-tree/publish` | `{groupId,publish}` → publish tree to a Group | fabric | auth* | F | LL:7789 |
| 20 | GET | `P/loginfo` | `{type:'LogInfo',data:{path,channel,exists,size,mtime}}` | log | S | L | LL:8753, 2581 |
| 21 | GET | `P/logslice?start=&bytes=` | Raw Game.log byte window; `bytes` clamp [1024, 524288] default 65536; `start` absent/`end` = tail; `{type:'LogSlice',data:{start,end,size,text}}`; 404 `{error:'Game.log not found — set the path in Settings or SC_LOGFILE'}` | log | S | L | LL:8759-8774 |
| 22 | POST | `P/reparse` | Start deterministic oldest-first re-parse job; returns job object (below) | log | S | L | LL:8776, 2616-2680 |
| 23 | GET | `P/reparse` | `{type:'Reparse',data:job}` job = `{status:'idle'\|'running'\|'done'\|'error',files,fileIndex,currentFile,lines,entries,byKind{},digest(hex64),startedAt,finishedAt,error}`; digest = chain `sha256(prev+sha256(canonicalJSON({type:'GoonCitizenLogEvent',payload})))`; Rust only needs counts+status (digest must match only if cross-checked with JS) | log | S | L | LL:8781 |
| 24 | GET | `P/activities`, `/players`, `/logins`, `/vehicles`, `/kills`, `/incaps`, `/deaths`, `/missionlog`, `/notifications`, `/messages` (=parsed log lines) | `{type:'Collection',data:[…]}` of session-scoped collections (caps: SESSION_LOG_CAP 2000, LL:99) | log | S | L | LL:9975-9979 |
| 25 | POST | same minus `messages,logins,notifications,incaps,deaths` | Unsigned local collection write (desktop) / signed ingest (hosted). Unused by the web UI — **skip in Rust** | log | S | skip | LL:9985-10013 |
| 26 | POST | `P/events` | Legacy signed batch ingest; 403 unless `ingest.httpEnable`/`SC_HTTP_INGEST=1` — **skip** | fabric | sig | skip | LL:9947 |

(*) `auth*` = in hosted/LAN-shared mode requires Bearer, else 401 (LL:7712-7716); loopback open.

### 2.3 Settings (desktop)

| # | Method | Path | Purpose | Sub | Auth | L/F | Src |
|---|---|---|---|---|---|---|---|
| 27 | GET | `/settings` (root only) | `{success:true,settings:{<allowed keys>},editable,allowedKeys:[…],runtime:{…}}`; `runtime` field list at LL:7889-7937 (logfile, channel, port, httpHost, httpSharedMode, offlineMode, mode, identity, uplink*, share*, fabric*, primaryGroupId/Color, groupOverlay, snapshots=SnapshotManager.stats(), bitcoin, documents, discord…). `adminToken` is never returned. Dashboard reads `runtime.{bitcoin,documents,primaryGroupColor,offlineMode,identity}` + `settings.{nickname,offlineMode}` (Dashboard.js:971-1000) | store | S | L (+F fields) | LL:7875 |
| 28 | PUT | `/settings/:name` (root only; body `{value}`) | Allow-listed keys only (`functions/settingsStore.js:21-77`, 55 keys). Returns updated settings + `requiresRestart`. `logfile`,`channel` require restart; `snapshots*` re-apply live via `_applySnapshotSettings` (LL:4947); `openAtLogin` + `groupOverlay` + `voice` are mirrored by the Electron shell (see overlay-capture.md); Fabric keys (`peers`,`fabricPort`,`shareLogsGlobal`,`groupChatSeal`,…) must be forwarded to the sidecar | store | auth* | L (fwd F keys) | LL:7945-8112 |
| 29 | PUT | `/settings/discord/secrets` | Write bot token/webhook to `discord.secrets.json` | discord | auth* | F | LL:8113 |
| 30 | POST | `/settings/primaryGroup/from-message` | Set primary group from a pasted share | fabric | auth* | F | LL:8133 |

### 2.4 Catalogs, map, fleets, snapshots (v1 core)

| # | Method | Path | Purpose | Sub | Auth | L/F | Src |
|---|---|---|---|---|---|---|---|
| 31 | GET | `P/ships?q=&limit=` (alias /) | Public ship catalog `{type:'ShipCatalog',data:[…],meta}`; default limit 40, max 200. **Also second liveness probe** | store | — | L | LL:8874; functions/shipCatalog.js |
| 32 | GET | `P/locations?q=&system=&hotspot=1&limit=` (alias /) | Location catalog search `{type:"LocationCatalog",data,meta}` (LL:8788-8808) | store | — | L | LL:8788 |
| 33 | GET | `P/locations/map?system=&view=galaxy\|body&body=&hidden=&hotspots=0&dest=name:count…` (alias /) | Layout JSON: `{type:'StarMap'\|'GalaxyMap'\|'BodyMap',data}`; StarMap `data.systems=[{code,name}]` appended | store | — | L | LL:8809-8842; functions/starmapLayout.js |
| 34 | GET | `P/locations/reports?limit=` | `{type:'LocationReports',data}` from store collection | store | S | L | LL:8843 |
| 35 | GET | `P/locations/:slug` | `{type:'LocationRecord',data}`; 404 `Location not found` | store | S | L | LL:8855-8870 (`_locationRecord` LL:3827) |
| 36 | GET | `P/fleets?scope=` (alias /) | `{type:'Collection',data:[FleetSummary]}`; all `/fleets*` need S | store | S | L | LL:8871-8890 |
| 37 | POST | `P/fleets` | Create (custom `{custom:true,ships[]}`) or import (`{json,path,sample}`) → `{type:'Fleet',data:summary}` | store | S | L | LL:8893-8903 |
| 38 | GET | `P/fleets/samples` | Bundled sample fleets | store | S | L | LL:8905 |
| 39 | POST/PUT | `P/fleets/:id/ships` | Add/replace ships | store | S | L | LL:8911 |
| 40 | DELETE | `P/fleets/:id/ships/:slug` | Remove ship | store | S | L | LL:8934 |
| 41 | GET/PUT/PATCH/DELETE | `P/fleets/:id[?full=1]` | Fleet CRUD (`full` adds `export`) | store | S | L | LL:8947; getFleet LL:11724 |
| 42 | POST | `P/fleets/:id/share` | Publish FleetShare to peers/groups | fabric | S | F | LL:8970 |
| 43 | GET | `P/snapshots?limit=&before=` | `{type:'Collection',data:[{id,ts,file,bytes,width,height}],stats}` newest first, limit ≤1000 | store | S | L | LL:8984; services/SnapshotManager.js:122 |
| 44 | DELETE | `P/snapshots` | Purge all → `{success:true,removed}` | store | S | L | LL:8992 |
| 45 | GET | `P/snapshots/:id/image` | `image/jpeg`, `Cache-Control: max-age=31536000, immutable`, streams file | store | S | L | LL:8998 |

### 2.5 RSI (new on feature/rsi; outbound scrape, no Fabric needed except pubkey)

| # | Method | Path | Purpose | Sub | Auth | L/F | Src |
|---|---|---|---|---|---|---|---|
| 46 | GET | `P/rsi/orgs/:sid` | `{type:'RsiOrganization',data,cached}`; scrape `https://robertsspaceindustries.com/orgs/<SID>` (HTML regex parse, 15-min in-process cache, UA `Mozilla/5.0 (compatible; GoonCitizen/1.0; +https://goon.vc) …`) | rsi | S | L | LL:8263; functions/rsiLookup.js:12-16, 106-190, 344 |
| 47 | GET | `P/rsi/citizens/:handle` | `{type:'RsiCitizen',data,cached,ownership}`; `?pubkey=` adds bio-token check | rsi | S | L | LL:8310; rsiLookup.js:191-282, 375 |
| 48 | GET | `P/rsi/claim` | `{type:'RsiOwnershipClaim',data:{claim:'g00n:<7hex>',pubkey,pubkeyHash,instructions}}`; hex = first 7 of `sha256(compressed_pubkey_bytes)`; 400 if identity locked. **Needs operator pubkey from the sidecar/shell** | rsi | S | L (pubkey via F) | LL:8270; functions/rsiOwnershipClaim.js:24-49 |
| 49 | GET | `P/rsi/citizens/:handle/verify?pubkey=` | Fetch bio, regex `\bg00n:([0-9a-fA-F]{7})\b`; `{type:'RsiOwnershipVerification',data:ownership,citizen,cached}` | rsi | S | L | LL:8288; `_verifyRsiOwnership` LL:3425 |
| 50 | GET | `P/groups/:id/rsi` | Org lookup for the group's `rsiTag` | rsi | S | F | LL:9712 |

### 2.6 Fabric-backed (proxy to sidecar)

Identity / login / devices

| # | Method | Path | Purpose | Sub | L/F | Src |
|---|---|---|---|---|---|---|
| 51 | GET,POST | `/sessions` | D-011 client-signed site login create/poll (Passport) | fabric | F | functions/fabricSiteLogin.js:25-34 |
| 52 | GET | `/sessions/:id` | poll | fabric | F | fabricSiteLogin.js |
| 53 | POST | `/sessions/:id/signatures` | complete → Bearer `delegationToken` (8 h) | fabric | F | fabricSiteLogin.js:41 |
| 54 | POST | `/device-links` | create offer (D-013) | fabric | F | functions/fabricDeviceLinkRelay.js |
| 55 | GET,DELETE | `/device-links/:id` | poll / cancel | fabric | F | same |
| 56 | POST | `/device-links/:id/signatures` | complete/attest | fabric | F | same |
| 57 | POST/GET | `P/device-links/{offer,tick,cancel,accept}`, `/current`, `/pending` | Android loopback device-link client | fabric | F | functions/fabricDeviceLinkLocalHttp.js |
| 58 | POST/DELETE | `P/auth` | Legacy Schnorr login `{pubkey,payload:{intent:'login',ts±5min},signature}` → `{token,pubkey,expiresAt}`; DELETE revokes | fabric | F | LL:9008-9017, 5903 |
| 59 | GET | `P/identity/cluster` (alias /) | IdentityCrossSign cluster snapshot | fabric | F | LL:9018 |
| 60 | GET,POST | `P/identity/cluster/sync` (alias /) | **Polled by DataSyncStatus (15 s) and LinkedDevices (8 s)**; export/ingest/publish/dial | fabric | F | LL:9032 |
| 61 | POST | `P/identity/session` (alias /) | Android-only xprv restore — **do not implement** | fabric | skip | LL:9067 |
| 62 | POST | `P/identity/cross-sign` (alias /) | cross-sign publish/ingest | fabric | F | LL:9088 |
| 63 | GET,PUT | `P/profile`, `P/profiles/:id`, `P/presence`, `P/presence/ship`, `P/presence/roster` (alias /) | Local PeerProfile / presence (Dashboard polls presence chip 15 s, Identity 15 s, Fleet 30 s) | fabric | F | LL:8249-8375 |
| 64 | GET | `P/overlay/primary-group` | Overlay HUD payload (polled 2.5 s by `overlay.html`) | fabric | F (fallback L) | LL:7666, 12181 |

Peers / Fabric message log / Discord

| # | Method | Path | Purpose | Sub | L/F | Src |
|---|---|---|---|---|---|---|
| 65 | GET,POST | `P/peers` (alias /) | roster / AddPeer (Peers tab 5 s) | fabric | F | LL:8153 |
| 66 | POST | `P/peers/announce`, `P/peers/restore-seeds` (alias /) | P2P_PEERING_OFFER / reseed | fabric | F | LL:8194, 8234 |
| 67 | GET,POST,DELETE | `P/peers/:id` (alias /) | detail / patch / remove | fabric | F | LL:8723 |
| 68 | GET | `P/network/observe` (alias /) | Hub observe (60 s server-side timer, LL:4940) | fabric | F | LL:8714 |
| 69 | GET,DELETE | `P/fabric/messages` (alias /) | Fabric AMP log (`?format=collection`) — FabricMessages tab polls 2 s | fabric | F | LL:8376 |
| 70 | POST,DELETE | `P/fabric/messages/clear`, POST `/pause`, `/resume`, `/decode`; GET `/tree`, `/:hash` | log controls | fabric | F | LL:8407-8470 |
| 71 | GET,POST,DELETE | `P/discord/link` (alias /) | Discord↔Fabric link | discord | F | LL:8470 |
| 72 | GET | `P/discord/links`, `/guilds`, `/guilds/:id/{channels,members,roles}`, `/channels/:id`, `/coordination[/:requestId]`, `P/world-view`, `/discord/world-view` (alias /) | Discord catalog / coordination | discord | F | LL:8505-8712 |
| 73 | GET | `P/search?q=` (alias /) | AppSearch (header search box) over groups/chat/people/files | fabric | F | LL:8549; functions/appSearch.js |
| 74 | GET | `P/collections/:kind/:id`, `P/files/:id` | record pages | fabric | F | LL:8558-8569 |
| 75 | POST | `P/files/:id/pin`, `/cluster-sync` | pin to profile / sync devices | fabric | F | LL:8575, 8595 |

Chat / groups / voice / notes

| # | Method | Path | Purpose | Sub | L/F | Src |
|---|---|---|---|---|---|---|
| 76 | GET | `P/chat/channels` | channel list | fabric | F | LL:9291 |
| 77 | GET,POST | `P/chat/messages?channel=&limit=` | Chat tab polls 3 s; GlobalChatDock 3 s | fabric | F | LL:9295 |
| 78 | POST | `P/chat/messages/:id/pin`, `/receipt` | pin / delivery ack | fabric | F | LL:9503, 9541 |
| 79 | GET,POST | `P/delivery/:hash`, `/delivery/:hash/receipt` | delivery summary / receipt | fabric | F | LL:9555, 9569 |
| 80 | GET,POST | `P/groups` | list / create | fabric | F | LL:9586 |
| 81 | GET,POST | `P/groups/:id/share`; POST `P/groups/share/ingest` | opaque `fabric:` share | fabric | F | LL:9616, 9640 |
| 82 | POST | `P/groups/:id/invites`, `/invites/:inviteId/{accept,reject}` | federation invites | fabric | F | LL:9655, 9682 |
| 83 | GET,PUT | `P/groups/:id` | detail / update | fabric | F | LL:9695 |
| 84 | GET | `P/groups/:id/fleets`, `/statechain`; POST `/members`; GET/POST `/proposals`, POST `/proposals/:id/votes`, GET/POST `/applications`; POST `P/group-applications/:id/decision`; GET `P/groupaudit` | group governance | fabric | F | LL:9738-9939 |
| 85 | GET/POST | `P/voice`, `/voice/signals`, `/voice/leave`, `/voice/ptt`, `P/groups/:id/voice{,/join,/leave,/signal,/speaking}` | group voice (ActiveVoicePanel polls 1.5 s/1 s/300 ms) | fabric | F | LL:9135; functions/groupVoiceHttp.js |
| 86 | GET,POST | `P/notes`, `/notes/:id`(GET,PUT), `/notes/:id/share`, `/notes/:id/pin` | identity notes | fabric | F | LL:9212-9264 |
| 87 | GET,POST,PUT,DELETE | `P/local-groups[/:id[/members[/:actor]]]` | operator-local tag groups | fabric | F | LL:9144-9183 |

Missions register / wallet / documents (player-posted missions, not log missions)

| # | Method | Path | Purpose | Sub | L/F | Src |
|---|---|---|---|---|---|---|
| 88 | GET,POST | `P/missions` | register list/create (Missions tab polls 8 s) | fabric | F | LL:10016-10043 |
| 89 | GET | `P/missions/:id`, `/missions/:id/applications` | detail | fabric | F | LL:10044, 10088 |
| 90 | POST | `P/missions/:id/{cancel,apply,broadcast,claim,payout}`, GET/POST `/share`, GET/POST `/escrow` | mission actions / escrow | fabric+wallet | F | LL:10090-10215, 10578-10620 |
| 91 | GET,POST | `P/missionbroadcasts`, `/missionbroadcasts/:id/{accept,ignore}`, `P/inbox`, `/inbox/:id/{dismiss,ignore}` | Notifications tab 5 s; MissionBroadcastBanner 4 s | fabric | F | LL:10135-10213 |
| 92 | GET | `P/applications`, `/claims`, `/validations`, `/audit`; POST `/applications/:id/decision`, `/claims/:id/validate` | register audit | fabric | F | LL:10062-10232 |
| 93 | GET | `P/wallet` | escrow summary + bitcoin runtime | wallet | F | LL:10240 |
| 94 | GET,POST | `P/bitcoin/{status,wallet,receive,transactions,utxos,send,faucet}` | Hub HTTP proxy (token injected server-side) | wallet | F | LL:10263-10360 |
| 95 | GET,POST | `P/groups/:id/wallet`, `/withdrawals`, POST `/withdrawals/:id/{witness,finalize}` | group Taproot wallet | wallet | F | LL:10473-10573 |
| 96 | GET,POST | `P/documents`, `/documents/inventory`, `/documents/offers`, `/documents/:id`, POST `/publish`, `/cluster-sync`, `/purchase`(501), `/claim`(501) | document exchange (gated `settings.documents.enable`) | fabric | F | LL:10363-10470 |

### 2.7 Owner features (fork branches; Rust-local since Wave 2d)

Source: the fork's branches, not `feature/rsi`: `origin/feat/death-report` `functions/deathReportHttp.js` (DR), `origin/feat/shard-capture` `functions/shardHttp.js` (SH), `origin/feat/ledger` `functions/ledgerHttp.js` (LH), `origin/feature/mining-calculator` `app/server.js:297` (MC). Every route is served **with and without** the `P` prefix (the JS mounted DR/SH/LH both ways; MC only under `P`, Rust adds the bare alias). All are local only (D-017): nothing is published.

| # | Method | Path | Answer | Src |
|---|---|---|---|---|
| 97 | GET | `deathreports?limit=&offset=&cause=&status=&player=` | `{type:'Collection',total,data:[ListRow]}` newest first; limit `parseInt \|\| 50` clamped 1..500, offset >= 0 | DR |
| 97 | POST | `deathreports/rescan` `{all:true}` or `{path}` | `{type:'DeathReportRescan',files,lines,created,updated,skippedDuplicates}`; 400 `path or all:true required` / `path is not a known log file (…)`; 409 `death report rescan already running` | DR |
| 97 | GET | `deathreports/:id` (`[0-9a-f]{32}`) | `{type:'DeathReport',data:Report}`; 404 `Death report not found`; any other id shape is the generic 404 | DR |
| 97 | GET | `deathreports/:id/export?format=md\|json` | download, `text/markdown; charset=utf-8` or `application/json`, `Content-Disposition: attachment; filename="death-report-<id8>.<fmt>"`; 400 `format must be md or json` | DR |
| 97 | DELETE | `deathreports/:id` | `{type:'DeathReportRemoved',id}`; 404 | DR |
| 98 | GET | `shard` | `{type:'ShardCapture',enabled:true,current,counts,shards,regions,handoffsByPlace,authorityByPlace}` | SH |
| 98 | GET | `shard/events?kind=joins\|handoffs\|authority&limit=` | `{type:'Collection',kind,total,data}` newest first; kind default `handoffs` else 400; limit `\|\| 200` clamped 1..5000 | SH |
| 98 | GET | `shard/export.csv` | `text/csv; charset=utf-8`, `shard-capture.csv` | SH |
| 98 | POST | `shard/rescan` | `{type:'ShardRescan',files,lines,added,skippedDuplicates}`; body and 400/409 as DR | SH |
| 98 | any | `shard*` while capture is off | 503 `{enabled:false,error:'Shard capture is off (…)'}`; other methods 405 `{error:'method not allowed'}` | SH |
| 99 | GET | `ledger?from=&to=&system=&locationId=&direction=&kind=&includeNonSuccess=1&limit=&offset=` | `{type:'Collection',total,data:[Row]}`, oldest first, paged from the newest end; limit `intParam` 5000 (1..20000) | LH |
| 99 | GET | `ledger/summary?from=&to=` | `{type:'LedgerSummary',count,spend,income,net,bySystem}` (Success rows) | LH |
| 99 | GET | `ledger/stats` | `{type:'LedgerStats',transactions,commodityNamesLearned,pendingUnpaired}` (no `filesIngested`: no per-file cursors in Rust) | LH |
| 99 | GET | `ledger/export.csv?includeNonSuccess=1` | `text/csv; charset=utf-8`, `ledger.csv` | LH |
| 99 | POST | `ledger/ingest` | `{type:'LedgerIngest',filesFound,filesScanned,filesSkippedUnchanged:0,transactionsAdded,…stats}`; body and 400/409 as DR | LH |
| 99 | POST | `ledger/action` `{action:'learnLocation'\|'learnItem',id,display}` | `{type:'LedgerAction',ok:true,action,id}`; id trimmed, display stripped of C0/C1 controls; 400 `id and display required` / `id or display too long` (200 / 120 UTF-16 units) / `unknown action` | LH |
| 100 | GET | `mining/reference` | the baked reference JSON (gc-ledger `REFERENCE_JSON`) | MC |

Rust implementation (verified by `gc-server/tests/features.rs` with fakes and `gc-app/tests/server_features.rs` end to end):
- gc-server owns paths, methods, limits, id and body checks and framing (`src/features.rs`); the data comes through the traits `DeathReports`, `ShardCapture`, `LedgerRoutes` and the reference text in `ServerConfig::features`. gc-server does not depend on gc-insights or gc-ledger: `gc_app::assemble` returns `ServerFeeds` (the observers' shared state) and `Runtime::start` turns it into `Features` once gc-core runs (`ServerFeeds::features(core.replayer())`). A server without features leaves these paths to the old fallthrough.
- Rescan / ingest call gc-core's `Replayer` (`Core::replay`): start, 409 when a replay of that observer already runs (also one started from the screen), then wait up to `RESCAN_WAIT` (5 min) for the end and answer the observer's counts; past that, 202 `{type, running:true}` (new; the JS always waited). A `{path}` body is checked against the live log plus the corpus file list (resolved paths, case-blind on Windows), but the replay covers every known file (idempotent by id).
- Stricter than the JS: a non-loopback peer gets 401 (`Authentication required …`) on every one of these routes, since this server cannot check a sidecar session; cross-site requests are refused by the server-wide Origin guard (403 `Forbidden origin`, not the JS `cross-origin request refused`), and a body must be `application/json` (415). Filter values longer than 256 characters are cut.
- Differences in data (inferred harmless for the dashboard, which reads none of them): `current.shard` has no `env`/`index`; `regions` key order follows serde_json (sorted); ledger stats has no `filesIngested`.

## 3. `GET /services/star-citizen/monitor?limit=N` — exact shape

Dashboard `poll()` (components/Dashboard.js:1320) calls `…/monitor?limit=300` every **2000 ms** (setInterval Dashboard.js:855-858, only while `state.auto` true and not static/visitor). `limit` default 250, hard max 1000 (LL:7806). `newest(arr)=arr.slice(-limit).reverse()` (newest first). Handler LL:7804-7848. Every key below is always present unless noted. 401 only in hosted mode.

```jsonc
{
  "status": "STARTED|STARTING|STOPPED|…",      // state.status (LL:5827 get status). SPA: online = STARTED||STARTING
  "startedAt": "ISO|null",                      // state.startedAt
  "now": "ISO",                                 // server clock; SPA shows 'updated hh:mm:ss'
  "loginfo": { "path": "string|null", "channel": "string|null", "exists": false, "size": 0, "mtime": "ISO|null" },   // LL:2581
  "reparse": { "status":"idle|running|done|error", "files":0, "fileIndex":0, "currentFile":"basename|null",
               "lines":0, "entries":0, "byKind":{"<kind>":0}, "digest":"hex64", "startedAt":"ISO|null",
               "finishedAt":"ISO|null", "error":"string|null" },     // idle form is just {"status":"idle"}
  "corpus": { /* §2 row 13 LogCorpus shape; cached CORPUS_CACHE_MS (LL:5506) */ },
  "historySync": { "status":"idle|running|done|error", "files":0, "fileIndex":0, "lines":0,
                   "startedAt":"ISO|null", "finishedAt":"ISO|null" /* + error/currentFile on error paths LL:5269-5320 */ },
  "channel": "LIVE|PTU|EPTU|HOTFIX|TECH-PREVIEW|null",   // from settings.channel or path of Game.log (channelFromPath)
  "session": {                                  // current game session; keys appear as header lines are parsed (parseSessionInfo)
    "startedOn": "string", "detectedAt": "ISO", "channel": "string",
    "branch": "string?", "changelist": "string?"  /* + build/hardware keys, additive; SPA reads branch+changelist to build "channel · branch · changelist" */ },
  "sessions": [ /* ≤50 session objects of the same shape, oldest→newest (LL:10759-10762) */ ],
  "missions": [ MissionGroup … ],               // _missionGroupsSnapshot(min(limit,250)); newest by lastSeen when capped (LL:5798)
  "missionStats": { "accepted":0,"completed":0,"abandoned":0,"failed":0,"deactivated":0,"active":0 },   // LL:5811
  "kills":  [ Kill … ],                         // newest-first
  "deaths": [ Death … ],                        // newest-first
  "feed": { "items":[ FeedItem … ], "categories":[["chat","Chat"],["mission","Missions"],["combat","Combat"],["player","Players"],["quantum","Quantum"],["broadcast","Broadcasts"],["note","Notes"],["notify","HUD"],["log","Other"]], "sources":[["local","Local"],["peer","Peers"],["group","Groups"]] },   // functions/liveFeed.js:689-730
  "sharing": { "logs": false, "logsActive": false, "logsTargets": null /* null=all, else [address] */, "offline": false },
  "counts": {
    "missions":0, "deaths":0, "players":0, "sessions":0,        // cumulative (history.json) — header defaults
    "completed":0, "abandoned":0, "failed":0,                    // cumulative outcomes
    "session": { "activities":0,"players":0,"logins":0,"vehicles":0,"kills":0,"incaps":0,"deaths":0,
                 "missionlog":0,"missions":0,"notifications":0,"combat":0,"logs":0,"flagged":0 },   // LL:5759, session-scoped
    // legacy aliases (copy of counts.session.*):
    "activities":0,"kills":0,"incaps":0,"vehicles":0,"logins":0,"missionlog":0,"notifications":0,"combat":0,"logs":0,"flagged":0
  },
  "recent":  [ Recent … ],                      // newest-first, buffer cap 500 (LL:10673)
  "flagged": [ Recent … ]                       // newest-first, buffer cap 2000 (LL:10677)
}
```
`counts` base fields come from `cumulativeCounts(history)` (functions/cumulativeHistory.js:398): `missions,deaths,sessions,players,quantum,quantumSelect,quantumArrive,incap,crimestat,completed,abandoned,failed,deactivated` — only the 7 listed above are copied into the monitor `counts`.

**MissionGroup** (LL:5775 `_formatMissionGroup`): `{id,title(last notification text|null),generator|null,type(missionType(generator)),firstSeen,lastSeen,startedAt|null,endedAt|null,outcome:'Complete|Abandon|Fail|Deactivate|null',reason|null,status(outcome||'Active'|null),contractId|null,player|null,objectives:[objective records keyed by ObjectiveId],notifications:[{text,timestamp,…}]}`.

**Kill** (LL:10679): `{id,killer,victim,weapon,weaponClass,zone,damageType,killerId,victimId,killerNpc:bool,victimNpc:bool,involves:'kill|death|other',timestamp,raw}`. NB: SC stopped logging kills after 4.3.0 (comment LL:10716); expect empty on current builds.

**Death** (LL:10713): `{id,kind:'player:death',player:<sessionHandle|null>,bodyId,timestamp,raw}`.

**Recent** (LL:10669): `{seq:int(monotonic),kind,tag,verified:bool,timestamp,recognized:bool(kind not log:raw/log:notice),raw:string}`. `flagged` = recent rows where kind is `kill|vehicle:destroy|mission:*` or `raw` matches `INTEREST_HINTS` regex.

**FeedItem** (liveFeed.js itemFromKill:440 and siblings; `finalizeItem` :193): `{id,ts,category,source:'local|peer|group',sourceId|null,kind,label,who|null,body,meta|null,badges:[{kind,value,label?}],raw|null,hasRaw:bool,provenance:{label,detail,peerAlias,peerId,…}}`; ids prefixed by type (`kill:`…); sorted by `ts` desc then `id`; limit applies to items (≤2000). Chat/broadcast/inbox item kinds are F-sourced (omit when sidecar down).

Rust notes: keep field *names and order-insensitive presence*; SPA tolerates missing optional arrays via `|| []` (Dashboard.js:1345-1356) but reads `d.session` unguarded-ish (`d.session || {}`) and `d.counts || this.state.counts`.

## 4. Subsystem notes needed by the route handlers

- **Log tailing:** poller, not fs.watch: `_pollTimer = setTimeout(_poll, 700)` (LL:10883), offset `_pos`, partial-line carry, survives rotation. Seed at start from the *tail* ≤ `SEED_MAX_BYTES` 8 MiB (LL:105, 13885-13893). Caps: SESSION_LOG_CAP 2000, `sessions` ≤50, `recent` 500, `flagged` 2000.
- **Startup history fold:** `_syncCumulativeHistory` walks every Game.log + logbackups into `settingsDir/history.json` (progress in `historySync`, LL:581, 5269-5320; yields every `FOLD_YIELD_EVERY` 200 lines, LL:109). This is the heaviest startup work in the JS app (candidate for the reported boot lag; see overlay-capture.md §6).
- **Parser:** `functions/parser.js` (RULES array, 506 lines): kinds incl. `player:login, session:start, mission:{contract,marker,start,end,objective,notification}, player:{incap,crimestat,death}, hud:notification, quantum:{select,arrive,route}, vehicle:destroy, kill, inventory:*, party:marker`. Port the regexes 1:1 (they are also served by `/rules`).
- **Local store:** Fabric `Store` collections used by L routes: `settings`, `snapshots`, `fleets`, location reports, `history.json`, `cursors`. Rust: one SQLite file + `history.json`-compatible export (so Node sidecar and Rust can share `settingsDir`). The sidecar owns the Fabric collections (`chatmessages`, `groups`, `missions`, `inbox`…).

## 5. Counts

Rows above are route *entries* (a path template or tight group, one row each; multi-method rows count once).

- **Local (Rust implements):** rows 1-3, 6-18, 20-24, 27-28, 31-41, 43-49 = see tally below.
- **Fabric-backed (proxy):** rows 4-5, 19, 29-30, 42, 50-96.
- **Owner features (local, Wave 2d):** rows 97-100 (section 2.7).
- **Skip:** 25, 26, 57-android-only parts, 61.
Tally is stated in the final report (counted from this table; row groupings are coarse — the underlying `if` branches in LL:7576-10640 number ~262 `req.method/pathname` tests).

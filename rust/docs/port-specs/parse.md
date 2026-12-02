# gc-parse port spec

Source of truth (JS, read-only): `functions/parser.js` (506 lines), `functions/liveFeed.js` (773), `functions/cumulativeHistory.js` (idFor). Base = this repo @ b9c88e6. Owner features come from `origin/feat/death-report`, `origin/feat/ledger`, `origin/feat/shard-capture`, `origin/feature/mining-calculator` of Neo's fork (b9c88e6 is not in that clone; paths below are branch-relative). Citations are `file:line`.

## 0. Golden-file harness: JS entry points to call

Generate expected output by running these under Node and diffing JSON (key order is not significant; numbers are JS doubles).

| Call | Returns | Cite |
|---|---|---|
| `parseLine(raw)` | `{timestamp, channel, tag, rest, raw, kind, verified, ...ruleFields}` | parser.js:374-389 |
| `parseSessionInfo(line)` | `{key, value}` or `null` | parser.js:441-448 |
| `missionType(name)`, `missionFaction(name)` | string (`'Other'` / `'Unknown'` defaults) | parser.js:484-504 |
| `shipName(id)`, `isNPC(name)` | `string\|null`, `bool` | parser.js:401-423 |
| `categoryForKind(kind)`, `summarizeRecent(ev)`, `buildLiveFeed(inputs, opts)`, `filterLiveFeed(items, filters)` | see section 4 | liveFeed.js:48, 237, 689, 737 |
| `idFor(str)` | sha256 hex, first 32 chars | cumulativeHistory.js:23-25 |
| `createDeathDetector(opts).feed(lineNo, raw)` / `.flush()` | `[{type, report}]` | deathDetector.js:70,241,439 (branch) |
| `matchSignal(raw)` (death, shard) | `{signal, ts, fields[, verified]}` or `null` | deathSignatures.js:191, shardSignals.js:113 |
| `createShardTracker(opts).feed(raw)` | `[{type, record}]` | shardTracker.js:40,61 |
| `parseLedgerLine(raw)`, `new TransactionLedger({file:null}).observe(line, ctx)` | event or `null`; committed row or `null` | TransactionLedger.js:203,422 |
| `MiningCalc.compute(input, ref)` | result object | mining-calc.js:82 |

Golden inputs: every line of `tests/relay/fixtures/*.log` plus the owner fixtures listed in section 6, plus a hand-made line per rule. Run `parseLine` per line, serialize the whole object, compare field-by-field. `verified` is always `true` (see 2.3).

## 1. Line grammar

```
LINE = /^<([^>]+)>\s*(?:\[(\w+)\]\s*)?(?:<([^>]+)>)?\s*(.*)$/        parser.js:25
```
Example: `<2026-06-09T06:23:07.643Z> [Notice] <EventType> remainder`. Groups: 1 timestamp (kept as raw string, never parsed here), 2 channel (`Notice`, `Error`, ...; `null` if absent), 3 tag = the first `<...>` after the channel (`null` if absent), 4 rest (`''` if empty). No match (no leading `<ts>`): `{timestamp:null, channel:null, tag:null, rest:line, raw:line}` (parser.js:377-379). `raw` is always the full input line.

Matching algorithm (parser.js:381-388): iterate RULES in array order; skip rule if `rule.tag` is set and `!== base.tag`; `hit = rest.match(test) || line.match(test)` (rule tests the remainder first, then the whole raw line; untagged R3 `SeedGameRulesAndMode>` needs the raw line because the `<...>` tag is stripped from `rest`); first hit wins: `Object.assign(base, {kind, verified: rule.verified !== false}, fields(hit))`. No hit: `kind = tag ? 'log:notice' : 'log:raw'`, `verified:true`. Unmatched optional groups yield `undefined` except R33 `inventory:personal`, which maps `result` to `m[4] || null`.

Rust regex porting traps (the rules must behave byte-for-byte):
- JS `\d \w \s \b` are ASCII (`\s` also matches U+FEFF and U+00A0, `.` excludes `\r    `). Rust `regex` is Unicode by default: use `(?-u:...)`/`regex::bytes` or ASCII classes, and strip `\r` before matching (tail splits on `\r?\n`, LiveRelay.js:10906).
- R11 `mission:notification` uses a negative lookahead `(?!00000000-0000-0000-0000-000000000000\])`: the `regex` crate has none; use `fancy-regex`, or capture the id and reject all-zero (a rejected line must still fall through to R12-R15, so a zero-MissionId notification becomes `hud:notification`).
- R24 `party:marker` uses flag `i`. Lazy `.*?` and `$` (no `m` flag) behave the same in both engines.
- Rules R52/R53 (`RegisterUniverseHierarchy_Mid/_End`, test `/$/`) match any rest; the tag alone selects them.
- Rule order is semantic: `mission:notification` < `player:incap` < `player:crimestat` < `player:death` < `hud:notification`, all on tag `SHUDEvent_OnNotification` (parser.js:96-138); a zero-MissionId notification falls through to the later rules.

## 2. Rules

### 2.1 Event kinds (55 rules, 50 distinct kinds)
`player:login, character:status, session:gamemode, session:level, session:start, mission:contract, mission:marker, mission:start, mission:end, mission:objective, mission:notification, player:incap, player:crimestat, player:death, hud:notification, quantum:select, quantum:arrive, quantum:route, session:disconnect, mission:objective:marker (add/remove), vehicle:control, vehicle:stow, party:marker, mission:objective:state, hud:notification:update, inventory:{attachment, query:start, query:elapsed, query:api-elapsed, request, request:processing, personal, token (x2 rules), move:add, request:completed, access:terminate, ui:remove, player:request:complete}, vehicle:list:{request (x2 rules), result}, social:{group-cache, player-instance}, comms:connection, grpc:stream:start, grpc:channel:{create, reuse}, session:channel:connected, session:universe:register (x3 rules: begin/mid/end), kill, vehicle:destroy`, fallbacks `log:notice`, `log:raw`.

### 2.2 VERIFIED / UNVERIFIED flags
The header (parser.js:16-23) lists an UNVERIFIED class, but no rule in the file sets `verified:false`; the only explicit flag is `vehicle:control` `verified: true` (parser.js:176). So every parsed event reports `verified:true`; keep the field. Provenance from the comments, to preserve as doc comments in the Rust table: VERIFIED against the real hangar log (R1-R5, parser.js:29); real combat-mission session 2026-06-12 (mission rules, :56); 4.7/4.8 corpus (`mission:marker` :65, `mission:end` :83-86, `mission:start` :73-77); 617 incap lines (:104-107); CrimeStat ~409 lines (:113); death marker verified on 4.7.175-4.8.180, 3 players (:120-127); quantum rules verified on Jul 2026 LIVE backups (:139); disconnect, objective-marker (~4.7k), stow (~740), party marker (~2.3k) verified on `samples/` (:157-190); `mission:objective:state` observed on 4.9.0 LIVE (:193). `kill` and `vehicle:destroy` formats are verified on SC <= 4.3.0 only; they never fire on 4.3.2+ logs (:341-353). They must still be ported (historical logs, the death detector's `actor_death` path).

### 2.3 Complete rule table, verbatim (generated from `RULES`, order preserved)
Each regex below is `String(rule.test)` and must be ported byte-for-byte (modulo the Rust syntax traps above). `fields` is the exact JS arrow function: `m[n]` is capture group n of the hit.

**R1** (parser.js:31) `player:login` | tag `Legacy login response`
```
/User Login Success - Handle\[([^\]]+)\]/
```
fields: `(m) => ({ handle: m[1] })`

**R2** (parser.js:36) `character:status` | tag `AccountLoginCharacterStatus_Character`
```
/geid (\d+)/
```
fields: `(m) => ({ geid: m[1] })`

**R3** (parser.js:41) `session:gamemode` | tag `(none)`
```
/SeedGameRulesAndMode(?: Success)?>.*GameMode\[([^\]]+)\]/
```
fields: `(m) => ({ gameMode: m[1] })`

**R4** (parser.js:46) `session:level` | tag `(none)`
```
/Loading level (\w+)/
```
fields: `(m) => ({ level: m[1] })`

**R5** (parser.js:51) `session:start` | tag `(none)`
```
/Log started on (.+?)\s*$/
```
fields: `(m) => ({ startedOn: m[1] })`

**R6** (parser.js:60) `mission:contract` | tag `GenerateLocationProperty`
```
/contract:\s*(\S+)/
```
fields: `(m) => ({ contract: m[1] })`

**R7** (parser.js:68) `mission:marker` | tag `CLocalMissionPhaseMarker::CreateMarker`
```
/missionId \[([0-9a-fA-F-]+)\].*?generator name \[([^\]]+)\]/
```
fields: `(m) => ({ missionId: m[1], generator: m[2] })`

**R8** (parser.js:78) `mission:start` | tag `CSCPlayerMissionLog::MissionStartCommsNotification`
```
/ContractId:\s*\[([0-9a-fA-F-]+)\]\.\s*MissionId:\s*([0-9a-fA-F-]+)/
```
fields: `(m) => ({ contractId: m[1], missionId: m[2] })`

**R9** (parser.js:87) `mission:end` | tag `EndMission`
```
/MissionId\[([0-9a-fA-F-]+)\] Player\[([^\]]+)\] PlayerId\[(\d+)\] CompletionType\[([^\]]+)\] Reason\[([^\]]+)\]/
```
fields: `(m) => ({ missionId: m[1], player: m[2], playerId: m[3], completionType: m[4], reason: m[5] })`

**R10** (parser.js:92) `mission:objective` | tag `CMissionLogEntry::UpdateActiveObjective`
```
/id=([0-9a-fA-F-]+).*?\[Text=([^\]]*)\]/
```
fields: `(m) => ({ objectiveId: m[1], text: m[2] })`

**R11** (parser.js:99) `mission:notification` | tag `SHUDEvent_OnNotification`
```
/Added notification "([^"]*)".*?MissionId:\s*\[(?!00000000-0000-0000-0000-000000000000\])([0-9a-fA-F-]+)\].*?ObjectiveId:\s*\[([^\]]*)\]/
```
fields: `(m) => ({ text: m[1], missionId: m[2], objectiveId: m[3] })`

**R12** (parser.js:108) `player:incap` | tag `SHUDEvent_OnNotification`
```
/Added notification "(Incapacitated:[^"]*)"/
```
fields: `(m) => ({ text: m[1] })`

**R13** (parser.js:115) `player:crimestat` | tag `SHUDEvent_OnNotification`
```
/Added notification "(CrimeStat Rating (?:Increased|Decreased):\s*)"\s*\[(\d+)\]/
```
fields: `(m) => ({ text: (m[1] || '').trim(), delta: m[1].includes('Increased') ? 1 : -1, rating: m[2] })`

**R14** (parser.js:128) `player:death` | tag `Adding non kept item [CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement]`
```
/Item 'body_01_noMagicPocket_(\d+)/
```
fields: `(m) => ({ bodyId: m[1] })`

**R15** (parser.js:135) `hud:notification` | tag `SHUDEvent_OnNotification`
```
/Added notification "([^"]*)/
```
fields: `(m) => ({ text: m[1] })`

**R16** (parser.js:142) `quantum:select` | tag `Player Selected Quantum Target - Local`
```
/([A-Z]{3,5}_[A-Za-z0-9_]+\[\d+\])\|CSCItemNavigation::OnPlayerSelectedQuantumTarget\|Player has selected point ([^\s]+) as their destination/
```
fields: `(m) => ({ vehicle: m[1], destination: m[2] })`

**R17** (parser.js:147) `quantum:arrive` | tag `Quantum Drive Arrived - Arrived at Final Destination`
```
/([A-Z]{3,5}_[A-Za-z0-9_]+\[\d+\])\|CSCItemNavigation::OnQuantumDriveArrived\|/
```
fields: `(m) => ({ vehicle: m[1] })`

**R18** (parser.js:152) `quantum:route` | tag `Calculate Route`
```
/([A-Z]{3,5}_[A-Za-z0-9_]+\[\d+\])\|CSCItemNavigation::CalculateRoute\|Projected Start Location is (.+?) for route to destination ([^\s\[]+)/
```
fields: `(m) => ({ vehicle: m[1], origin: m[2].trim(), destination: m[3] })`

**R19** (parser.js:158) `session:disconnect` | tag `Channel Disconnected`
```
/cause=(\d+)\s+reason="([^"]*)".*hostType="([^"]+)".*nickname="([^"]*)".*playerGEID=(\d+)/
```
fields: `(m) => ({ cause: m[1], reason: m[2], hostType: m[3], nickname: m[4], playerGeid: m[5] })`

**R20** (parser.js:164) `mission:objective:marker` | tag `CObjectiveMarkerComponent::AddToPlayerDataBank`
```
/Player:\s*([^\[]+)\[(\d+)\].*missionId\[([0-9a-fA-F-]+)\],\s*objectiveId\[([0-9a-fA-F-]+)\]/
```
fields: `(m) => ({ action: 'add', player: m[1].trim(), playerId: m[2], missionId: m[3], objectiveId: m[4] })`

**R21** (parser.js:169) `mission:objective:marker` | tag `CObjectiveMarkerComponent::RemoveFromPlayerDataBank`
```
/Player:\s*([^\[]+)\[(\d+)\].*missionId\[([0-9a-fA-F-]+)\],\s*objectiveId\[([0-9a-fA-F-]+)\]/
```
fields: `(m) => ({ action: 'remove', player: m[1].trim(), playerId: m[2], missionId: m[3], objectiveId: m[4] })`

**R22** (parser.js:175) `vehicle:control` | tag `Vehicle Control Flow` | explicit verified:true
```
/CVehicleMovementBase::ClearDriver: Local client node \[\d+\] releasing control token for '([^']+)' \[(\d+)\]/
```
fields: `(m) => ({ action: 'clear', vehicle: m[1], vehicleId: m[2] })`

**R23** (parser.js:182) `vehicle:stow` | tag `LandingArea_UnregisterFromExternalSystems_StowingVehicle`
```
/Attempting to stow current vehicle \[(\d+)\]/
```
fields: `(m) => ({ vehicleId: m[1] })`

**R24** (parser.js:188) `party:marker` | tag `CPartyMarkerComponent RWES`
```
/Streamed (in|out) party marker id (\d+)\.?\s*TrackedEntityId:\s*(\d+)/i
```
fields: `(m) => ({ action: m[1].toLowerCase(), markerId: m[2], entityId: m[3] })`

**R25** (parser.js:194) `mission:objective:state` | tag `ObjectiveUpserted`
```
/mission_id ([0-9a-fA-F-]+) - objective_id ([0-9a-fA-F-]+) - state ([A-Z_]+) - created (\d+) - flags=([^\[]+)/
```
fields: `(m) => ({ missionId: m[1], objectiveId: m[2], state: m[3], created: m[4], flags: m[5].trim() })`

**R26** (parser.js:201) `hud:notification:update` | tag `UpdateNotificationItem`
```
/Notification "([^"]*)/
```
fields: `(m) => ({ text: m[1] })`

**R27** (parser.js:206) `inventory:attachment` | tag `AttachmentReceived`
```
/Player\[([^\]]+)\] Attachment\[([^,\]]+),\s*([^,\]]+),\s*(\d+)\] Status\[([^\]]+)\] Port\[([^\]]+)\]/
```
fields: `(m) => ({ player: m[1], itemId: m[2], itemClass: m[3], entityId: m[4], status: m[5], port: m[6] })`

**R28** (parser.js:211) `inventory:query:start` | tag `Query Inventory`
```
/Request\[(\d+)\]\s+Inventory\[([^\]]+)\]/
```
fields: `(m) => ({ requestId: m[1], inventory: m[2] })`

**R29** (parser.js:216) `inventory:query:elapsed` | tag `Query Inventory`
```
/Request\[(\d+)\]\s+Elapsed\[([0-9.]+)\].*AsyncQueryInventoryData/
```
fields: `(m) => ({ requestId: m[1], elapsed: m[2] })`

**R30** (parser.js:221) `inventory:query:api-elapsed` | tag `Query Inventory`
```
/Elapsed\[([0-9.]+)\] for IInventoryAPI::AsyncQueryInventory/
```
fields: `(m) => ({ elapsed: m[1] })`

**R31** (parser.js:226) `inventory:request` | tag `InventoryManagementRequest`
```
/(?:Attempting queuing of |Queued )Request\[(\d+)\] Type\[([^\]]+)\] for '([^']+)' \[(\d+)\]/
```
fields: `(m) => ({ requestId: m[1], requestType: m[2], player: m[3], playerId: m[4] })`

**R32** (parser.js:231) `inventory:request:processing` | tag `InventoryManagementRequest`
```
/Processing Request\[(\d+)\] Type\[([^\]]+)\] for '([^']+)' \[(\d+)\]/
```
fields: `(m) => ({ requestId: m[1], requestType: m[2], player: m[3], playerId: m[4] })`

**R33** (parser.js:236) `inventory:personal` | tag `Request Personal Inventory Data`
```
/Inventory data Request\[(\d+)\] (sent|completed) for Player\[([^\]]+)\](?: Result\[([^\]]+)\])?/
```
fields: `(m) => ({ requestId: m[1], phase: m[2], player: m[3], result: m[4] || null })`

**R34** (parser.js:241) `inventory:token` | tag `Inventory Token Flow`
```
/Requesting access token for User\[([^,\]]+),\s*(\d+)\] on Inventory\[([^,\]]+),\s*(\d+)\]/
```
fields: `(m) => ({ action: 'request', player: m[1], playerId: m[2], inventoryName: m[3], inventoryId: m[4] })`

**R35** (parser.js:246) `inventory:token` | tag `Inventory Token Flow`
```
/Relinquishing access token\[granted:\s*(\d+)\] for User\[(\d+)\] on Entity\[([^,\]]+),\s*(\d+)\]/
```
fields: `(m) => ({ action: 'relinquish', granted: m[1], playerId: m[2], entityName: m[3], entityId: m[4] })`

**R36** (parser.js:251) `inventory:move:add` | tag `Add Inventory Management Move`
```
/New request\[(\d+)\] Player\[([^\]]+)\] Type\[([^\]]+)\] SourceInventory\[([^\]]+)\] TargetInventory\[([^\]]+)\]/
```
fields: `(m) => ({ requestId: m[1], player: m[2], requestType: m[3], sourceInventory: m[4], targetInventory: m[5] })`

**R37** (parser.js:256) `inventory:request:completed` | tag `Inventory Request Completed`
```
/Request\[(\d+)\] Player\[([^\]]+)\] Result\[([^\]]+)\] Elapsed\[([0-9.]+)\] PendingMoves\[(\d+)\]/
```
fields: `(m) => ({ requestId: m[1], player: m[2], result: m[3], elapsed: m[4], pendingMoves: m[5] })`

**R38** (parser.js:261) `inventory:access:terminate` | tag `Request Terminate Access To Inventory`
```
/Player\[([^\]]+)\] terminating access to \[([^\]]+)\]/
```
fields: `(m) => ({ player: m[1], inventory: m[2] })`

**R39** (parser.js:266) `inventory:ui:remove` | tag `Remove Inventory Container UI`
```
/Player\[([^\]]+)\] inventory \[([^\]]+)\] removed from UI/
```
fields: `(m) => ({ player: m[1], inventory: m[2] })`

**R40** (parser.js:271) `inventory:player:request:complete` | tag `Player Inventory Request Complete`
```
/Request\[(\d+)\] for '([^']+)' \[(\d+)\] Type\[([^\]]+)\] Result\[([^\]]+)\]/
```
fields: `(m) => ({ requestId: m[1], player: m[2], playerId: m[3], requestType: m[4], result: m[5] })`

**R41** (parser.js:276) `vehicle:list:request` | tag `OnRequestFetchVehicles`
```
/Fetching player vehicle list/
```
fields: `() => ({ phase: 'fetch' })`

**R42** (parser.js:281) `vehicle:list:request` | tag `OnRequestFetchVehicles`
```
/Querying (location|hangar) inventory for player \[(\d+)\] at location \[(\d+)\]/
```
fields: `(m) => ({ phase: 'query-inventory', scope: m[1], playerId: m[2], locationId: m[3] })`

**R43** (parser.js:286) `vehicle:list:result` | tag `VehicleListQuery`
```
/player (\d+) completed\. Retrieved (\d+) entitlements out of (\d+) vehicules/
```
fields: `(m) => ({ playerId: m[1], entitlements: m[2], total: m[3] })`

**R44** (parser.js:291) `social:group-cache` | tag `Update group cache`
```
/^(Start|Success)\b/
```
fields: `(m) => ({ phase: m[1].toLowerCase() })`

**R45** (parser.js:296) `social:player-instance` | tag `Get player instance info`
```
/player (\d+)/
```
fields: `(m) => ({ playerId: m[1] })`

**R46** (parser.js:301) `comms:connection` | tag `Connection Flow`
```
/Update bubble (created|removed).*for ([^[]+) \[(\d+)\].*partner ([^[]+) \[(\d+)\]/
```
fields: `(m) => ({ action: m[1], player: m[2].trim(), playerId: m[3], partner: m[4].trim(), partnerId: m[5] })`

**R47** (parser.js:306) `grpc:stream:start` | tag `Stream started`
```
/Result:\s*([A-Z]+)\(([-\d]+)\)/
```
fields: `(m) => ({ result: m[1], code: m[2] })`

**R48** (parser.js:311) `grpc:channel:create` | tag `CreateChannel`
```
/for '([^']+)' to endpoint ([^\s]+) \(transport security: (\d+)\)/
```
fields: `(m) => ({ service: m[1], endpoint: m[2], transportSecurity: m[3] })`

**R49** (parser.js:316) `grpc:channel:reuse` | tag `ReuseChannel`
```
/for '([^']+)' to endpoint ([^\s]+) \(transport security: (\d+)\)/
```
fields: `(m) => ({ service: m[1], endpoint: m[2], transportSecurity: m[3] })`

**R50** (parser.js:321) `session:channel:connected` | tag `Channel Connection Complete`
```
/map="([^"]+)".*gamerules="([^"]+)".*hostType="([^"]+)".*nickname="([^"]+)".*playerGEID=(\d+)/
```
fields: `(m) => ({ map: m[1], gameRules: m[2], hostType: m[3], nickname: m[4], playerGeid: m[5] })`

**R51** (parser.js:326) `session:universe:register` | tag `RegisterUniverseHierarchy_Begin`
```
/nodeCount="(\d+)".*commonDataPrecached="([^"]+)"/
```
fields: `(m) => ({ phase: 'begin', nodeCount: m[1], commonDataPrecached: m[2] })`

**R52** (parser.js:331) `session:universe:register` | tag `RegisterUniverseHierarchy_Mid`
```
/$/
```
fields: `() => ({ phase: 'mid' })`

**R53** (parser.js:336) `session:universe:register` | tag `RegisterUniverseHierarchy_End`
```
/$/
```
fields: `() => ({ phase: 'end' })`

**R54** (parser.js:355) `kill` | tag `Actor Death`
```
/CActor::Kill: '([^']+)' \[(\d+)\] in zone '([^']+)' killed by '([^']+)' \[(\d+)\] using '([^']+)' \[Class ([^\]]+)\] with damage type '([^']+)' from direction x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+)/
```
fields: `(m) => ({ victim: m[1], victimId: m[2], zone: m[3], killer: m[4], killerId: m[5], weapon: m[6], weaponClass: m[7], damageType: m[8], dirX: m[9], dirY: m[10], dirZ: m[11] })`

**R55** (parser.js:364) `vehicle:destroy` | tag `Vehicle Destruction`
```
/Vehicle '([^']+)' \[(\d+)\] in zone '([^']+)' \[pos x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+) vel x: ([-\d.]+), y: ([-\d.]+), z: ([-\d.]+)\] driven by '([^']+)' \[(\d+)\] advanced from destroy level (\d+) to (\d+) caused by '([^']+)' \[(\d+)\] with '([^']+)'/
```
fields: `(m) => ({ vehicle: m[1], vehicleId: m[2], zone: m[3], driver: m[10], driverId: m[11], fromLevel: m[12], toLevel: m[13], attacker: m[14], cause: m[14], attackerId: m[15], damageType: m[16] })`

Notes on specific rules: R14 `player:death` tag is literally `Adding non kept item [CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement]` (the tag group is `[^>]+`, so brackets are part of it); `player:crimestat` computes `delta = m[1].includes('Increased') ? 1 : -1` and `text = (m[1]||'').trim()` with `rating` kept as a string; `vehicle:destroy` fills both `cause` and `attacker` from group 14 (parser.js:369); `kill` keeps direction components as strings.

## 3. Helper functions

```
shipName(id): null if falsy/no match. SHIP_ID = new RegExp('(?:' + SHIP_PREFIXES.join('|') + ')_([A-Za-z0-9_]+?)_\\d{6,}')   parser.js:394-409
SHIP_PREFIXES = ORIG AEGS ANVL CRUS MISC RSI DRAK ARGO ESPR KLWE GRIN XNAA XIAN BANU GAMA TMBL VNCL CNOU MRAI KRIG GAMA MIRAI AOPOA UBEE   (GAMA appears twice; harmless)
then: m[1].replace(/_/g,' ').replace(/([a-z])([A-Z])/g,'$1 $2').trim()      e.g. RSI_Aurora_Mk2_480167582679 -> "Aurora Mk2"
isNPC(name): false if falsy; true if any NPC_INDICATORS substring is contained; true if length > 40 (UTF-16 units); true if count of '-' >= 3.   parser.js:416-423
missionType(name): 'Other' if falsy; first MISSION_TYPES regex that matches name -> category; else FACTION_TYPES[ lower(name.split('_')[0]) ] ; else 'Other'.   :484-490
missionFaction(name): 'Unknown' if falsy; head = name.split('_')[0]; head.replace(/([a-z0-9])([A-Z])/g,'$1 $2').trim() || 'Unknown'.   :497-504
parseSessionInfo(line): first SESSION_FIELDS regex that matches wins -> {key, value: m[1]}.   :441-448
```
Order matters in `missionType` (first match wins; `Bounty` before `Mercenary/Defense`; e.g. a name containing `hunt` is Bounty).

MISSION_TYPES (order = priority):
```
/killship|killnpc|fpskill|bountyhunter|assassinat|stationassault|shipwaveattack|headhunters|\bhunt/i  ->  Bounty
/mercenary|enforcement|security|patrol|ambush|defend|escort|protect/i  ->  Mercenary/Defense
/haul|cargo|deliver|recovercargo|courier/i  ->  Hauling
/recoveritem|recoverdata|recover|investigat|salvage|missingperson/i  ->  Recovery
/mining|resourcegather|gather|extract/i  ->  Mining
/facilitydelve|delve|\bfps/i  ->  FPS/Facility
/destroyitems|sabotage|destroy/i  ->  Sabotage
/collector/i  ->  Event
```
FACTION_TYPES:
```
{"cleanair":"Event","vaughn":"Bounty","intersec":"Mercenary/Defense","foxwell":"Mercenary/Defense","foxwellenforcement":"Mercenary/Defense","headhunters":"Bounty","citizensforprosperity":"Bounty","roughandready":"Mercenary/Defense","shubin":"Mining","shubininterstellar":"Mining","hockrow":"Recovery","hockrowagency":"Recovery","adagio":"Recovery","tarpits":"Recovery","ftl":"Hauling","unitedwayfarersclub":"Support","wayfarers":"Support"}
```
NPC_INDICATORS:
```
["PU_Pilots","PU_Human","AI_CRIM","AI_","_NPC_","NPC_Archetypes","Kopion_","Criminal-Pilot","Security-","Pirate-","-Pilot_Light_","-Pilot_Medium_","-Pilot_Heavy_"]
```
SESSION_FIELDS:
```
fileVersion  /FileVersion:\s*(.+?)\s*$/
branch  /Branch:\s*(.+?)\s*$/
changelist  /Changelist:\s*(\d+)/
builtOn  /Built on\s*(.+?)\s*$/
cpu  /Host CPU:\s*(.+?)\s*$/
cpuCores  /Logical CPU Count:\s*(\d+)/
ramInstalledMB  /(\d+)MB physical memory installed/
gpu  /D3D Adapter: Description:\s*(.+?)\s*$/
gpuVramMB  /DedicatedVidMem\w*\s*=\s*(\d+)/
hostname  /network hostname:\s*(.+?)\s*$/
```

## 4. liveFeed.js derivations (functions/liveFeed.js)

- `FEED_CATEGORIES` (:16-26): chat, mission, combat, player, quantum, broadcast, note, notify(label HUD), log(label Other). `FEED_SOURCES` local/peer/group; default `['local']` (:29-36).
- `categoryForKind(kind)` (:48-75), in order: `ChatMessage|chat`->chat; `MissionBroadcast|broadcast`->broadcast; NoteShare/NoteUpdate/IdentityNote/IdentityNoteUpdate or prefix `LocalGroup`->note; prefix `mission:` or `Mission`->mission; Group*/Federation* kinds (GroupChange, GroupOffer, GroupCreated, GroupIngest, GroupApplication, GroupApplicationDecision, FederationInvite, FederationInviteDecision, GroupChangeProposal, GroupChangeVote)->broadcast; `kill|player:death|player:incap|vehicle:destroy`->combat; prefix `quantum:`->quantum; `hud:notification`->notify; `player:login|player:crimestat` or prefix `session:`->player; `log:raw|log:notice|''|log`->log; prefix `player:`->player; else log. Note `hud:notification:update` and all `inventory:`/`vehicle:`(non-destroy)/`social:`/`comms:`/`grpc:`/`party:`/`character:` kinds land in `log`.
- `summarizeRecent(ev)` (:237-282): strips prefix with three regexes (`/^<\d{4}-\d{2}-\d{2}T[^>]+>\s*/`, `/^\[(Notice|Error|Warning|Display)\]\s*/i`, `/^<[^>]+>\s*/`), `firstQuoted = /'([^']{2,80})'/`; kind-specific strings: quantum:select "Selected quantum target: Q", quantum:arrive "Arrived at Q", quantum:route "Plotted route to Q", session:start "Game session started", session:level "Loading <level>" via `/Loading level\s+(\S+)/i`, session:gamemode "Game mode ready", session:disconnect "<nickname> disconnected" via `/nickname="([^"]+)"/`, player:crimestat "CrimeStat: Q", character:status "Character: Q", inventory:* humanizeKind, vehicle:* (not destroy) "humanizeKind: Q", mission:* Q or rest[0..160], log:notice rest[0..160] or "Game notice", log:raw/unrecognized rest[0..140], default rest[0..160]. `humanizeKind` (:211): `replace(/^[a-z]+:/, m => m.slice(0,-1)+' ')`, `:`->` · `, `_`->space.
- Feed item shape (all `itemFrom*`): `{id, ts, category, source, sourceId, kind, label, who, body, meta, badges[{kind,value,label}], raw, hasRaw, provenance{origin,peerId,peerAlias,label,detail}}`. Id prefixes: `chat:`, `bcast:`, `kill:`, `death:`, `incap:`, `veh:`, `mission:`, `hud:`, `login:`, `inbox:`, `log:<seq>:<ts>:<kind>`.
- `badge()` drops empty values; `badges()` dedupes on `kind:value` (:109-127). `BADGE_KINDS` (:39-42).
- `buildLiveFeed(inputs, {limit=400 clamp 1..2000, aliases, profiles, selfPubkey})` (:689-730): push order chat, broadcasts, kills, deaths, incaps, vehicles, missionlog, notifications, logins, inbox, then `recent`; `seen` set dedupes by item id; `recent` rows skipped when `ev.recognized && STRUCTURED_KINDS.has(ev.kind)` (kill, player:death, player:incap, vehicle:destroy, mission:contract/objective/notification/marker/start/end, hud:notification, player:login; :672-677); sort by `ts` descending string compare, ties by `String(id)` descending `localeCompare`; slice to limit. `localeCompare` is locale-sensitive in JS: use plain byte compare in Rust and keep ids ASCII.
- `itemFromKill`: label `death` iff `involves==='death'`; NPC badges from `killerNpc===true || isNPC(killer)` (:440-443). `itemFromDeath` body `"<player|You> died"` + `" (corpse marked for recovery)"` when `bodyId` (:469-490).
- Mission body/typing: `missionFriendlyBody` (:284-312) with `text||contract||generator`; `itemFromMission` calls `missionType(generator||contract||text)`, `missionFaction(generator)`; badges omit `Other`/`Unknown`.
- `filterLiveFeed`: lowercase haystack of body, raw, who, kind, label, badge text, provenance fields; any keyword substring (:737-752).

### Relay routing that decides what the parser output means (services/LiveRelay.js:10651-10799)
Per line: `id = idFor(line)`; `recognized = kind not in {log:raw, log:notice}` (:10670); `recent` record `{seq, kind, tag, verified, timestamp, recognized, raw}` pushed, cap 500 (:10671-10673); flagged buffer (kill, vehicle:destroy, any `mission:*`, or `INTEREST_HINTS`, :136) cap 2000. Kill: `involves = killer===sessionHandle ? 'kill' : victim===sessionHandle ? 'death' : 'other'` (:10688). `player:login` sets `_sessionHandle`. `player:death` and `player:incap` take `player = sessionHandle`, never the log. `COMBAT_OBJECTIVE = /\b(defeat|defeated|destroy|destroyed|eliminate|eliminated|hostile|wave|waves|bounty|kill)\b/i` (:140) tags objective text as combat progress (:10841).

## 5. Owner features

### 5.1 Deaths (origin/feat/death-report: deathSignatures.js, deathDetector.js, deathReport.js, deathReportStore.js)

Two layers. The base `player:death` rule (R14) fires once per death on the corpse body line; the branch adds a state machine keyed on richer signals. `matchSignal(raw)` (deathSignatures.js:191-224): for each SIGNATURES entry in order, skip unless `line.indexOf(hint) !== -1`, strip `/^<(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z)> ?/`, run `test` on the remainder (note: remainder includes `[Notice] <Tag> ...`), return `{signal, ts, verified, fields}`. Fallback: lines containing `<Actor Death>` or `<Vehicle Destruction>` go through `parseLine` and become `actor_death` / `vehicle_destruction` signals. Signatures (regexes verbatim; `hint` is a pre-filter substring and part of behavior):

- `session_build` VERIFIED hint `BackupNameAttachment`
```
/BackupNameAttachment="\s*Build\((\d+)\)/
```
- `session_start` VERIFIED hint `Log started on`
```
/Log started on (.+?)\s*$/
```
- `login_character` VERIFIED hint `<AccountLoginCharacterStatus_Character>`
```
/<AccountLoginCharacterStatus_Character> Character: .*? geid (\d+) - accountId \d+ - name (\S+) - state (\S+)/
```
- `login_handle` VERIFIED hint `<Legacy login response>`
```
/<Legacy login response> .*?Handle\[([^\]]+)\]/
```
- `fatal_collision` VERIFIED hint `<FatalCollision>`
```
/<FatalCollision> Fatal Collision occured for vehicle (\S+) \[Part: ([^,]+), Pos: x: (-?[\d.]+), y: (-?[\d.]+), z: (-?[\d.]+), Zone: ([^,]+), PlayerPilot: ([01])\] after hitting entity: (.+?) \[Zone: ([^\s\]]*) State: ([^\]]*)\]\. Hit Pos: x: (-?[\d.]+), y: (-?[\d.]+), z: (-?[\d.]+), Distance: (-?[\d.]+), Relative Vel: x: (-?[\d.]+), y: (-?[\d.]+), z: (-?[\d.]+), Collider \[Id: (-?\d+), Name: ([^,]*), PhysType: (-?\d+), Entity: ([^,]*), LocalExtents: [^\]]*\], LastFrameTime \(ms\): ([\d.]+)/
```
- `clear_driver` VERIFIED hint `CVehicleMovementBase::ClearDriver`
```
/CVehicleMovementBase::ClearDriver: Local client node \[(\d+)\] releasing control token for '([^']+)' \[(\d+)\]/
```
- `actor_dead` VERIFIED hint `<[ActorState] Dead>`
```
/<\[ActorState\] Dead> .*?Actor '([^']+)' \[(\d+)\] ejected from zone '([^']+)' \[(\d+)\] to zone '([^']+)' \[(\d+)\] due to ([^[]+?)\.?\s*\[/
```
- `incapacitated` VERIFIED hint `"Incapacitated:`
```
/<SHUDEvent_OnNotification> Added notification "Incapacitated:/
```
- `corpse_item` VERIFIED hint `PopulateItemPortForItemRecoveryEntitlement`
```
/\[CSCActorCorpseUtils::PopulateItemPortForItemRecoveryEntitlement\]> Item '([^\s']+) - Class\(([^)]+)\)[^']*', Recorded data is: Port Name '([^']+)', Class GUID: '([0-9a-f-]+)'(?:, KeptId: '(\d+)')?/
```
- `corpse_marker` VERIFIED hint `name = CorpseMarker_`
```
/Force detaching ENTITY ATTACHMENT id = (\d+) name = CorpseMarker_\d+ to unblock removal of parent id = (\d+) name = (\S+)/
```
- `bind_layout` VERIFIED hint `<Bind Change Layout Player>`
```
/<Bind Change Layout Player> .*?entityId=(\d+), className="Player"/
```
- `bind_end` VERIFIED hint `<Recv Bind Batch End Player>`
```
/<Recv Bind Batch End Player> .*?playerGEID=(\d+)/
```
- `spawned` VERIFIED hint `[CSessionManager::OnClientSpawned]`
```
/\[CSessionManager::OnClientSpawned\] Spawned!/
```
- `inventory_location` VERIFIED hint `<Update Inventory Location>`
```
/<Update Inventory Location> Player \[([^\]]+)\] is changing location\. Landing \[(\d+)\] -> \[(\d+)\]\. Location \[(\d+)\] -> \[(\d+)\]/
```
- `route` VERIFIED hint `CSCItemNavigation::CalculateRoute`
```
/\| (\S+)\[\d+\]\|CSCItemNavigation::CalculateRoute\|Projected Start Location is (.+?) for route to destination (\S+)/
```
- `quantum_target` VERIFIED hint `OnPlayerSelectedQuantumTarget`
```
/\| (\S+)\[\d+\]\|CSCItemNavigation::OnPlayerSelectedQuantumTarget\|/
```
- `no_route` VERIFIED hint `GetStarmapRouteSegmentData|No Route loaded!`
```
/CSCItemNavigation::GetStarmapRouteSegmentData\|No Route loaded!/
```
- `inventory_closed` VERIFIED hint `<Close Inventory Grid>`
```
/<Close Inventory Grid> Player\[([^\]]+)\] closing inventory/
```
- `cvar_displayinfo` VERIFIED hint `r_DisplayInfo = `
```
/^\s*r_DisplayInfo = (\d+)/
```

`fatal_collision` fields (deathSignatures.js:65-83): groups 1 vehicle, 2 part, 3-5 pos xyz, 6 zone, 7 playerPilot (`'1'`->true), 8 hitEntity, 14 distance, 15-17 relVel, `speed = sqrt(x^2+y^2+z^2)`, 18 colliderId, 19 colliderName, 21 colliderEntity, 22 frameMs; groups 9, 10, 11-13, 20 are matched but unused. `corpse_item`: `isBody = /^body_01_noMagicPocket$/.test(itemClass)`, `bodyId` = trailing `_(\d+)$` of instance (:114-115).

Detector (deathDetector.js). Pure state machine; `feed(lineNo, raw)` per line in file order, order by LINE not time (:18). Constants: OPEN_TIMEOUT 10 min, BURST_GAP 2 s, RESPAWN_LOCATION_WAIT 5 s, PRECEDING_INCAP_WINDOW 10 min, PASSENGER_COLLISION_WINDOW 30 s, SAME_DEATH_WINDOW 15 s, CONFIRMED_LINGER 10 min, CONTROL_RELEASE_WINDOW 5 s, MAX_EVIDENCE 400, MAX_ITEMS 600, NO_CLOCK_MAX_LINES 5000 (:33-53). `lineTime(raw)` requires `raw[0]=='<'` and `raw[25]=='>'` and parses chars 1..24 (:57-60).
- States: IDLE -> OPEN (pilot `fatal_collision`, `actor_dead` for me, `actor_death` victim me, `vehicle_destruction` toLevel>=2 driver me, or `corpse_item` isBody outside a burst) -> CONFIRMED (corpse body line or kill-of-me) -> closed. OPEN closes `unconfirmed` on respawn-without-corpse or 10 min log time. CONFIRMED closes on respawn (`bind_layout` + `bind_end` + `spawned`, plus `inventory_location` landing or 5 s expiry) or 10 min linger, or is superseded by a trigger more than 15 s after confirmation (`supersede`, :229-233).
- `isMe(geid,name)`: geid compare if both known, else name vs handle, else `null` (unknown) (:87-91). Identity: `login_character` with `state==='STATE_CURRENT'` sets geid and (if empty) handle; `login_handle` overwrites handle; `clear_driver` node id seeds geid (:272-303). `session_build`/`session_start` seen twice => `resetSession` (closes incident with `session-end`).
- Corpse manifest: the burst of `corpse_item` lines is NOT contiguous; it is bounded by time (`BURST_GAP_MS` between item timestamps), not by foreign lines. A burst that starts with gear and not a body (corpse LOOT) is ignored (:379-381). `death.confirmed` is announced once, when the burst times out, or on close.
- **Replay rule (must be a test):** `incapacitated` (`"Incapacitated:` HUD notice) NEVER opens an incident. While idle, or while CONFIRMED and not in a burst, it is stored as `idleIncap` for the NEXT incident (:347-360); on OPEN it annotates `incapacitatedAt` (first only). The real fixture replays this notice 78 s after respawn (lines 194 and 613 of `death-fatal-collision-pilot.log`; the multi-line continuation rows at 195/196 and 614/615 do not match the regex): output must still be exactly one confirmed incident. `close()` keeps an idle incap only if it is newer than the death's confirmation (:178-179). Likewise `AttachmentReceived` bursts and a bare `Spawned!` must not count as a respawn without the full bind-layout/bind-end/Spawned sequence (:22-25).
- Events: `{type:'death.opened'|'death.confirmed'|'death.closed', report}`; `flush()` closes with `end-of-log` (:439-443). `closeReason` in {respawn, superseded, timeout, session-end, end-of-log}.
- Report (deathReport.js:255-332): `buildReport(incident, {vehicleName, zoneName})` yields `{id, status(confirmed|unconfirmed|open), player, sessionId, build, logFile, lineStart, lineEnd, cause, summary, modifiers[], truncated, triggerAt, incapacitatedAt, incapSource, confirmedAt, respawnedAt, zone, zoneName, pos, vehicle, vehicleName, wasPilot, controlReleasedAt, impactPart, impactSpeed(2dp), relVel, collider, colliderEntity, colliderDistance, lastFrameMs, killer, weaponClass, damageType, bodyId, corpseId, respawnLocationId, closedBy, items[{itemClass,port,classGuid,category,kept}], itemsLost, itemsKept, timeline[], evidence[{line,at,signal}], inferred:true}`. `id = idFor('deathreport|body|<bodyId>')` when bodyId else `idFor('deathreport|trigger|<triggerAt>|<vehicle||player>')` (:61-64). `classifyCause` order: pilot collision, passenger collision, vehicle_destroyed_combat, kill (suicide / environmental / killed_by_npc via `isNPC` / killed_by_player), `vehicle_destroyed_unknown` if actorDead, else `unknown` (:125-144). Modifiers: `ttd_expired` (incap and confirmed), `possible_lag_spike` (frameMs > 100). `itemCategory`, `headline`, `vehicleDisplayName`, `zoneDisplayName` are plain string rules at deathReport.js:71-200; port them with golden tests, they drive UI text.
- Store (deathReportStore.js): keyed by report id; `upsertReport` replaces only if `richness` (confirmed 1000 + respawned 100 + evidence + items) is higher; sorted ascending by `confirmedAt||triggerAt`; cap 2000, oldest rolled off (:77-99). Reports carry no raw lines, GEIDs or item instance ids. Keep this store separate from history (:5-13).
- Base history coupling: `applyEvent` records `player:death` as `idFor('death|player|ts|bodyId')` (cumulativeHistory.js:193-204).

### 5.2 Ledger (origin/feat/ledger: services/TransactionLedger.js, self-contained; data/ledger/{items,locations}-seed.json)
No Signals file; `EVENT_TAGS` (TransactionLedger.js:50-74) are matched by `line.includes(tag)` in this order (first hit wins), and fields come from the universal token grammar:

```
TOKEN   = /([A-Za-z_][A-Za-z0-9_]*)\[([^\]]*)\]/g        (later duplicate keys overwrite, :86-96)
LINE    = /^<([^>]+)>/                                    (:85)
parseQuantity = /^(-?[\d.]+)\s*([A-Za-z]+)?$/ on trimmed value
LOCATION_ID = /^([A-Za-z]+)(\d+)([a-z])?_([A-Za-z0-9]+)_([A-Za-z0-9]+)_([A-Za-z0-9]+)_([A-Za-z0-9]+)_([A-Za-z0-9]+)_(\d+)$/   (:129)
location line extra: /Location\[([^\]]+)\]/ ; commodity hint: /commodityName\[(?:ResourceType\.)?([^\]]+)\]/
```
| substring tag | kind | verified | direction |
|---|---|---|---|
| `CEntityComponentShopUIProvider::SendShopBuyRequest` | buy_item_kiosk | true | spend |
| `CEntityComponentShoppingProvider::SendStandardItemBuyRequest` | buy_item_standard | true | spend |
| `CEntityComponentCommodityUIProvider::SendCommodityBuyRequest` | buy_commodity | true | spend |
| `CEntityComponentCommodityUIProvider::SendCommoditySellRequest` | sell_commodity | true | income |
| `CEntityComponentMiningShopUIProvider::OnRefineryRequest` | refinery_order | false | spend |
| `CEntityComponentShopUIProvider::RmShopFlowResponse` | shop_flow_response | true | - |
| `CEntityComponentShoppingProvider::RmShopFlowResponse` | shop_flow_response | false | - |
| `RequestLocationInventory` | location_request | true | - |
| `LoadShopInventoryData` | commodity_name_hint | false | - |

Event fields (:214-262): buy_item: `playerId, shopId, shopArchetype(=shopName), kioskId, amount=toNumber(client_price ?? price), currencyType, itemClass(=itemClassGUID), itemName, quantity, quantityUnit('each' default)`; buy_commodity: `amount=price, unitPrice=shopPricePerCentiSCU, resourceGuid=resourceGUID, boxSize, unitAmount, quantityUnit default 'cSCU'`; sell_commodity: `amount=amount, transactionMode`; refinery: `price`; response: `kioskState, result, type`; location: `player=Player, locationId`. `toNumber` = JS `parseFloat` (prefix parse, finite only).
State machine (:422-456, 458-487): per-context `{pending FIFO, lastLocation, session, ingest}`. `location_request` -> `lastLocation`. `commodity_name_hint` -> `commodityNames[guid]=name`. Any of the five request kinds -> `pending.push`; when `pending.length > MAX_PENDING (200)` the oldest is committed with `result:'Unknown'`. `shop_flow_response` -> `pending.shift()` and commit (pair by ARRIVAL ORDER, never by field match); response with empty queue is dropped. `flushPending` at end of file/session commits leftovers as `result:'Unknown'`. Commit id `= idFor([timestamp, shopId, kioskId, amount, quantity].join('|'))` (null/undefined join as empty string; numbers use JS shortest-round-trip formatting: replicate with `ryu`/`{}` and verify `1e21`-style cases never occur). Commit is idempotent on id. Row: `{id, utcTs, sessionFile, buildId, kind, direction, amountAuec, quantity, quantityUnit, unitPrice, itemClass, resourceGuid, shopArchetype, shopId, kioskId, locationId(=lastLocation at commit time), result(default 'Unknown'), verified, + resolved: locationDisplay, locationConfidence(exact|inferred|unresolved), locationSource, system, itemDisplay, resourceDisplay}`. Queries/summary/CSV default to `result==='Success'` only (:553-583). Persistence file `ledger.json` `{transactions{id->row}, cursors{abs path->{size,mtime}}, commodityNames, overrides{locations,items}}`, 2 s debounce (:340-364); cursor skip is exact `size` and `mtime` equality (:498). Resolution never invents a name (`resolveLocation` exact only when the seed pins exactly one candidate, :157-179). Own-property lookups only (`own()`, :116).

### 5.3 Shard capture (origin/feat/shard-capture: shardSignals.js, shardTracker.js, shardStore.js)
`matchSignal(raw)` (shardSignals.js:113-126): hint pre-filter, `test` runs on the WHOLE line (not the remainder), a `fields()` returning `null` (bad shard id) suppresses the signal. `parseShardId(id)`: reject unless `/^[A-Za-z0-9_-]{1,64}$/` and not `__proto__|constructor|prototype`; then `/^([a-z]+)_([a-z]+\d*[a-z]?)_(\d{6,})_(\d+)$/i` -> `{id, env, region, build, index}`, else `{id, nulls}` (:45-51). `IP = (\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})` (:31). Signatures:

- `session_build` hint `BackupNameAttachment`
```
/BackupNameAttachment="\s*Build\((\d+)\)/
```
- `login_handle` hint `<Legacy login response>`
```
/<Legacy login response> .*?Handle\[([^\]]+)\]/
```
- `join_pu` hint `<Join PU>`
```
/<Join PU> address\[(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})\] port\[(\d+)\] shard\[([A-Za-z0-9_-]{1,64})\](?: locationId\[(-?\d+)\])?/
```
- `replicant` hint `ViewName="Replicant `
```
/ViewName="Replicant (\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}):(\d+)"/
```
- `lost_authority` hint `Reason: Lost authority`
```
/<ActorAction_ResetActionState> .*?Player: (\S+) \[(\d+)\], Reason: Lost authority/
```
- `change_server` hint `<Change Server `
```
/<Change Server (Start|End)> IsShardPersisted\[(\d)\] IsServer\[(\d)\] IsMultiplayer\[(\d)\]/
```
- `shard_seed` hint `<ShardSeeding Success>`
```
/<ShardSeeding Success> ShardId\[([^\]]*)\]/
```
- `place_location` hint `<RequestLocationInventory>`
```
/<RequestLocationInventory> Player\[([^\]]+)\] requested inventory for Location\[([^\]]+)\]/
```
- `place_quantum` hint `OnPlayerSelectedQuantumTarget`
```
/OnPlayerSelectedQuantumTarget\|Player has selected point (\S+) as their destination/
```
- `place_route` hint `CSCItemNavigation::CalculateRoute|Projected Start Location is`
```
/CalculateRoute\|Projected Start Location is (.+?) for route to destination (\S+)/
```

Tracker (shardTracker.js:40-145), state `{build, shard, replicant, place, seenBuild}`. `session_build`: reset (shard, replicant, place) if a build line was already seen. `join_pu`: set shard, `replicant=null`, emit `join` `{id: idFor('shard-join|at|shardId|address|port'), at, address, port, locationId, logFile, shardId, region, build, place, placeKind, placeAt}`. `replicant`: if one is held and the endpoint differs, emit `handoff` `{id: idFor('shard-handoff|at|oldaddr|oldport|newaddr|newport'), from{address,port,since}, to{address,port}, ...}`; then set/replace replicant with `since=at`. `lost_authority`: ignore players matching `/^ui_entity/`; emit `authority` `{id: idFor('shard-authority|at|<addr:port or empty>'), replicant|null}`. `change_server`: emit `changeServer` `{id: idFor('shard-changeserver|at|phase'), phase, shardPersisted, server, multiplayer}` (not stored). `place_location|place_quantum|place_route` set `place={token, kind: kiosk|quantum-target|route-start, at}`. Handoff is evidence only, not proof of a server-boundary crossing (:11-23). Store `shard-capture.json` `{joins[], handoffs[], authority[], meta{savedAt}}`; caps 5000 each; `addEvent` dedupes by id, drops `place` longer than 200, and at the cap rejects records older than the oldest kept (shardStore.js:18, 59-82).

### 5.4 Mining calculator (origin/feature/mining-calculator: app/mining-calc.js, data/mining-reference.json)
No log parsing and no parser rules (DESIGN-mining-calculator.md lines ~119 and ~176 state this). It is a pure engine; port as a module in gc-parse (or a sibling `gc-mining`) fed by `mining-reference.json` (`{model{c:0.2,combine:'per-head',margin:0.15}, ships[], lasers[{id,name,power{min,max},resistance,instability,moduleSlots,...}], modules[{id,active,laserPower,resistance,instability,...}], gadgets[{id,resistance,instability}]}`).
`compute(input, ref)` (mining-calc.js:82-152), `input = {rock{mass,resistance,instability}, lasers[{head, modules[{id,active}]}], gadget, options{combine,margin}}`. `factor(p)=1+(Number(p)||0)/100`. Laser resolve (:29-42): pMax/pMin start from head power, `m`=factor(head.resistance), `inst`=factor(head.instability); only the first `moduleSlots` modules; a module with `mod.active && !slot.active` is skipped; else multiply pMax,pMin by factor(laserPower), m by factor(resistance), inst by factor(instability). `solve` (:46-68): `R=resistance/100`; `pooled`: `P=sum pMax`, `M=prod m * gadgetM`, `rEff=min(1,R*M)`, `rEff>=1 -> Infinity`, `pNeed = 0.2*mass/(1-rEff)`, `t=pNeed/P`; `per-head`: per laser `rEff_i=min(1,R*m_i*gadgetM)`, `cap=sum 5*pMax_i*(1-rEff_i)`, `t=mass/cap`, `pNeed=t*sum pMax`, reported `rEff` = mean; `cap<=0 -> t=Infinity`; no lasers or mass<=0 -> `{t:0,pNeed:0}`. `verdictFor(t, margin)`: not finite `unbreakable`; `t<=1-margin` `ok`; `t<=1` `marginal`; else `short`. Also `perLaser[]`, `bestSubset` (smallest bitmask subset size first, ascending mask, first with `t<=1-margin`), `tips[]` (gadgets and inactive consumables that reach `<=1-margin`, sorted by throttle), `iEff`/`iBand` (>=60 high, >=35 mid, else low), `massMax`. `round(v,d)=Math.round(v*10^d)/10^d` (half rounds toward +inf; use `floor(x+0.5)`). JSON cannot carry `Infinity`: JS `JSON.stringify` emits `null`; decide a Rust encoding (use `Option<f64>`/string) and document it in goldens.

## 6. Fixtures (paths)
- Base: `tests/relay/fixtures/sample-combat.log` (4 lines, uses `<Actor Death>` kills), `sample-missions.log` (14), `sample-quantum-crime.log` (11); `tests/relay/fixtures/identities.js` is not a log. `reports/install.log` is not a fixture.
- feat/death-report adds `tests/relay/fixtures/death-fatal-collision-pilot.log` (625 lines, build 12660092, one death).
- feat/ledger and feat/shard-capture add no log fixtures (only copies of the three base samples + `reports/install.log`); tests build lines inline.
- feature/mining-calculator: `test/fixtures/sample-audit.log` (6 lines), `sample-combat.log`, `sample-missions.log`.

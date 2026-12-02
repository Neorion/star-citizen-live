# gc-store port spec

Scope: durable cumulative history (`history.json`), the id/dedupe rules, `applyEvent`, `cumulativeCounts`, and the in-memory buffers the Live monitor reads. Source: `functions/cumulativeHistory.js` (all line cites without a prefix are this file), `services/LiveRelay.js` (prefix `LR`), `functions/logCorpus.js` (prefix `LC`). Base = this repo @ b9c88e6. Owner stores (deaths, ledger, shards) are in section 8.

## 1. history.json schema (`<settingsDir>/history.json`; emptyHistory :27-39, normalizeHistory :42-80)

```
{
  "missions":  [ {id, type, faction, outcome, player, ts, missionId|null, source} ],
  "deaths":    [ {id, player, ts, bodyId|null, source} ],
  "sessions":  [ {id, player, ts|null, source} ],
  "quantum":   [ {id, phase:'select'|'arrive', player, ts, destination|null, vehicle|null, source} ],
  "incap":     [ {id, player, ts, text|null, source} ],
  "crimestat": [ {id, player, ts, rating:number|null, delta:number|null, source} ],
  "heat":      { "<YYYY-MM>|<dow 0=Mon..6=Sun>|<hour 0-23>": <count>, ... },
  "players":   [ "<handle>", ... ],            // unique, insertion order
  "meta": { files, lines, generatedAt, lastFlushAt, ownerPubkey?, corpusFiles?, corpusSyncedAt? }
}
```
- `ts` is the raw log timestamp string (`2026-06-09T06:23:07.643Z`), never reformatted. `source` is `'local'` for this node's own log, otherwise a peer id (`historySource`, :148-153; a missing `source` on legacy rows means local, `isLocalHistoryRecord`, :159-163). `history._sources` (LR:5557) is a runtime-only map used by the snapshot builder, not persisted by `normalizeHistory`.
- `normalizeHistory` drops `missions/deaths/quantum/incap/crimestat` rows with no `ts` (sessions are kept without `ts`), back-fills a missing `id` by `idFor` over the same fields as `applyEvent` (:51, 56, 61, 66, 71, 76), de-duplicates `players` through a Set, copies `heat`, and merges `meta` over defaults `{files:0, lines:0, generatedAt:null, lastFlushAt:null}`. Note the legacy fallback ids are NOT identical to the live ones in all cases (e.g. mission fallback omits `missionId`, :51 vs :262; death fallback has `bodyId`, session fallback lacks the file path, :61 vs :332), so migrating an old file by recomputation can mint new ids: import with the id already present, only recompute when absent.
- `meta.files` is incremented once per never-before-seen file whose cursor start was 0 (:339). `meta.lines` is incremented per ingested archive line (:315), not per live line. `generatedAt` is set once (:96, :383). `saveHistory` (:91-101) stamps `lastFlushAt` and writes `<file>.tmp` then renames; `meta.ownerPubkey`, `corpusFiles`, `corpusSyncedAt` come from `stampHistoryOwnership` (LC:478-485). `loadHistory` returns an empty history on any read/parse error (:82-89), silently discarding a corrupt file: in Rust keep a `.bak` and surface the error.

## 2. Ids (`idFor`, :23-25; indexHistory :122-131)
`idFor(content) = hex(sha256(String(content)))[0..32]` (32 hex chars). Inputs are `parts.join('|')` where `null`/`undefined` become the empty string and numbers use JS `Number#toString`. Port bit-exact and golden-test it.

| record | id input (`applyEvent`) | line |
|---|---|---|
| death | `death \| player \| ts \| bodyId` (`player = ctx.handle \|\| ev.player \|\| 'unknown'`) | :195 |
| incap | `incap \| player \| ts \| text` | :208 |
| crimestat | `crimestat \| player \| ts \| rating \| delta` (rating is the matched STRING, delta is 1 or -1) | :222 |
| quantum | `quantum \| phase \| player \| ts \| destination \| vehicle` | :241 |
| mission | `mission \| player \| ts \| completionType \| missionId \| type` (`player = ev.player \|\| ctx.handle \|\| 'unknown'`, the opposite precedence from death) | :259-262 |
| session | `session \| <abs file path> \| <first session:start ts> \| player` | :332 |

`indexHistory` builds one `Set<id>` per collection (:122-131); in Rust this becomes `UNIQUE(id)` plus `INSERT OR IGNORE`, and `changed` = rows affected > 0. Risks to preserve or fix consciously: mission ids contain `type`, so the same mission ingested once with its `mission:marker` generator known and once without yields two ids; and `player` falls back to `'unknown'` when a rotated archive lacks a login line while the live tail has `_sessionHandle`, so the same death can be stored twice. Decide the canonical id (golden tests should assert the JS ids first, then you may migrate).

## 3. applyEvent semantics (:174-280)
`applyEvent(history, index, ev, ctx{handle, generators, countHeat, source}) -> bool changed`. `ev` is a `parseLine` object (see parse.md).
1. `player:login` with `handle`: `ensurePlayer(handle)`; changes only if new.
2. Heat (:184-191): if `ev.timestamp` parses (`Date.parse`) and `ctx.countHeat !== false`: key = `YYYY-MM|dow|hour` computed with LOCAL-time getters (`getFullYear`, `getMonth`, `getDay`, `getHours`), `dow = (getDay()+6)%7` (Monday=0); `heat[key] += 1`; **`changed = true` for every timestamped line**. Heat is therefore timezone-dependent (store the machine's offset at ingest or switch to UTC deliberately; the golden harness must pin `TZ`). Because of the unconditional `changed=true`, every parsed log line dirties history (see section 7).
3. `player:death` -> insert death (:193-204), `ensurePlayer`.
4. `player:incap` -> incap (:206-218). A replayed notice has a different `ts` so it is a second incap row; that is intended for incap (it is the death detector's job, not history's, to ignore replays).
5. `player:crimestat` -> crimestat with numeric `rating`/`delta` (:220-236).
6. `quantum:select` / `quantum:arrive` -> quantum row (`route` is not stored) (:238-256).
7. `mission:end` -> mission row `{type: missionType(gen[missionId] || ev.generator), faction: missionFaction(same), outcome: ev.completionType, ...}` (:258-277). `generators` maps missionId -> generator name, filled from `mission:marker` events during the same file (:319) or `LR:_historyGenerators` (LR:5527-5529).
8. `ensurePlayer` is called for every inserted record with `player !== 'unknown'`.
Not stored: sessions (created by `ingestFile`, not `applyEvent`), kills, vehicle events, notifications, objectives, inventory. Raw lines are never stored (header comment :6-7).
Live application (LR:5524-5547): `_applyHistoryEvent(ev, extra)` is a no-op until startup sync ends (`_historyApplyLive`, LR:5526); it records the generator for `mission:marker`, calls `applyLiveEvent` (= `applyEvent` with `countHeat:true`, :394-396) with `handle = _sessionHandle`; on change it marks dirty, appends to the optional event chain, and emits `history:updated`. `handleLogChange` calls it for login, death and `mission:*` inline (LR:10699, 10720, 10747) and, to avoid double-heat, for all other timestamped lines only in the tail block (LR:10790-10794).

## 4. cumulativeCounts (:398-420)
```
{ missions, deaths, sessions, players, quantum, quantumSelect, quantumArrive, incap, crimestat,
  completed, abandoned, failed, deactivated }
```
`completed|abandoned|failed|deactivated` count missions whose `outcome` is exactly `Complete|Abandon|Fail|Deactivate` (other outcomes counted only in `missions`). `quantum` = total rows, `quantumSelect/Arrive` split by `phase`. All are computed today by scanning arrays on demand (O(n) per call, called from monitor/analytics and logs, `LR:5355`). Rust: keep running counters (section 6) and assert in tests that they equal `COUNT(*)` after any sequence.
`historyLeaves(history)` (:423-443): `{id, kind, ts, player}` for kinds mission, death, quantum, incap, crimestat, session, sorted by `String(id).localeCompare` (use byte order; ids are hex). `summarizeCorpus(...).historyCounts` reads `missions, deaths, sessions, players` lengths and `meta.files|lines` (LC:461-468).

## 5. What the Live monitor needs (in memory, never in the database)
Bounded structures filled by `handleLogChange` (LR:10651-10799); keep the same caps so UI parity holds:

| structure | cap | notes |
|---|---|---|
| `recent[]` rows `{seq, kind, tag, verified, timestamp, recognized, raw}` | 500 (LR:10673) | FIFO, `seq` monotonic per process |
| `flagged[]` (kill, vehicle:destroy, `mission:*`, or `INTEREST_HINTS` match, LR:136) | 2000 (LR:10677) | same row shape |
| `state.logs`, `state.activities` (keyed by `idFor(line)`) | `SESSION_LOG_CAP` 2000 (LR:99) | `_rememberSession`: insertion-ordered queue per bucket; re-setting an existing id does NOT requeue; oldest evicted when over cap (LR:5742-5757) |
| `state.kills, incaps, deaths, vehicles, missionlog, notifications, logins, combatlog` | `SESSION_EVENT_CAP` 4000 (LR:101) | same helper |
| `sessions[]` (one per `session:start`) | 50 (LR:10761) | `{startedOn, detectedAt, channel, + SESSION_FIELDS keys}` |
| `state.players` keyed by lowercased handle `{id,name,firstSeen,lastSeen,logins}` | unbounded (distinct handles) | LR:10853-10866 |
| `state.objectives[id]` `{id, firstSeen, lastSeen, updates, text, combat?}` and `state.missionGroups[missionId]` `{id, firstSeen, lastSeen, startedAt, endedAt, outcome, reason, player, contractId, generator, objectiveIds{}, notifications[<=100]}` | monitor returns newest 250 groups (`MONITOR_MISSION_CAP`, LR:103) | LR:10805-10847 |
Derived/caches: seed replay of the last 8 MiB (LR:105); `CORPUS_CACHE_MS` 8000, `ANALYTICS_CACHE_MS` 4000, `FEED_STORE_CACHE_MS` 8000 (LR:106-108); `_analyticsCache` is invalidated on every dirty mark (LR:5242). Feed building (`buildLiveFeed`, limit 400 default, max 2000) reads these buffers, so ring-buffer types in Rust should expose `iter_newest_first()`.

## 6. Target design for gc-store (SQLite, append-only, running counters)
- One `rusqlite` database (`WAL`, `synchronous=NORMAL`), one writer task, batches committed per poll (700 ms) or per 4000 archive lines; never rewrite history.
- Tables: `missions`, `deaths`, `sessions`, `quantum`, `incap`, `crimestat` each `(id TEXT PRIMARY KEY, ..., source TEXT NOT NULL DEFAULT 'local')` with the fields in section 1 and `INSERT OR IGNORE`; `players(handle PRIMARY KEY, first_seen)`; `heat(ym TEXT, dow INT, hour INT, n INT, PRIMARY KEY(ym,dow,hour))` updated by `INSERT .. ON CONFLICT DO UPDATE SET n=n+excluded.n` from a per-batch in-memory accumulator (this alone removes the per-line dirtying); `counters(name PRIMARY KEY, n)` for the 13 `cumulativeCounts` fields, incremented in the same transaction only when the insert changed a row; `cursors(path PRIMARY KEY, size, mtime_ms)` written in the SAME transaction as the rows they cover (fixes the cursor/history split in tail.md); `meta(key PRIMARY KEY, value)`.
- Import path: read an existing `history.json` + `log-cursors.json` once, keep ids as-is, then rename the originals to `.imported`.
- Keep `source` so peer-ingested rows (Fabric snapshots) stay separable; `historyLeaves` becomes a `SELECT id,kind,ts,player ... ORDER BY id`.
- Do not store raw lines or the live monitor buffers.

## 7. Defect to NOT copy: full-history rewrite every 2 s
`_markHistoryDirty` (LR:5240-5249) sets dirty and, unless a timer exists, arms a 2000 ms timer that calls `_flushHistory`, which runs `saveHistory` (:91-101): `normalizeHistory` (deep-copies every row), `JSON.stringify` of the ENTIRE history, write `.tmp`, `rename`, then `saveCursors` (LR:5251-5260). The poller calls `_markHistoryDirty` after every non-empty poll (LR:10913) and `applyEvent` reports `changed=true` for every timestamped line (section 3.2), so during play history.json (grows with every mission, death, hop and heat cell, for the life of the install) is serialized and replaced about every 2 s on the main thread, plus a synchronous `saveHistory`/`saveCursors` on `stop()` (LR:13936). Serialization cost scales with total history, not with new data, and the main-thread stall is a plausible contributor to the owner's lag reports (unconfirmed; profile it). The same pattern exists in the owner stores: `death-reports.json`, `shard-capture.json` (each full `JSON.stringify` + rename per save) and `ledger.json` (2 s debounce, `TransactionLedger._markDirty`).

## 8. Owner-feature stores (port as additional tables in the same DB)
- Death reports (feat/death-report `deathReportStore.js`): `{reports[], meta{savedAt}}`, upsert keyed by `report.id`, replace only when `richness` is greater, order by `confirmedAt||triggerAt`, cap 2000 oldest rolled off (:23, 77-99). Reports are kept out of `history.json` on purpose, because they hold gear manifest and position and history is shared with peers: keep a separate table and never join it into sync payloads.
- Shards (`shardStore.js`): `{joins[], handoffs[], authority[], meta}` caps 5000 each, id-deduped, at-cap policy rejects records older than the oldest kept (:18, 67-82); file `shard-capture.json`.
- Ledger (`TransactionLedger.js`): `ledger.json` `{transactions{id->row}, cursors{abs->{size, mtime}}, commodityNames, overrides}`; its cursor uses key `mtime` (not `mtimeMs`) and an exact size+mtime equality skip. Map to `ledger_tx`, `ledger_cursors`, `ledger_commodity_names`, `ledger_overrides`.
- Mining: no persistence.
- Golden tests for gc-store: feed `parseLine` output of every base fixture through `applyEvent` into an empty history (TZ pinned), dump the JSON, and compare ids, `heat`, `players`, `cumulativeCounts` against the Rust DB export; re-apply the same events and assert `changed=false` and identical counts (idempotency); apply archive-then-live and live-then-archive and assert the same row sets.

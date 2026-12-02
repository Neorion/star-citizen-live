# gc-tail port spec

Scope: find the Game.log, follow it live, and enumerate/consume historical logs with durable byte cursors. Source: `functions/locate.js`, `functions/logCorpus.js`, `functions/cumulativeHistory.js` (`ingestFile`, `syncFiles`, cursors), `services/LiveRelay.js` (poller, sync, flush), `main.js`. Base = this repo @ b9c88e6. gc-tail yields raw lines; gc-parse turns them into events; gc-store persists.

## 1. Locating the log (locate.js)

Resolution order, `resolveLogFile({explicit, channel, bases, statSync, existsSync, platform, homedir})` (locate.js:208-236) returns `{file, channel, source}`:
1. `explicit` (precedence in main.js:124: env `SC_LOGFILE` > persisted setting `logfile` > `settings/local.js` `logfile`) -> `source:'explicit'`, channel = `channelFromPath(explicit)`.
2. else candidates = bases x channels (`channel` forced by env `SC_CHANNEL` > persisted > local settings, main.js:125; else all KNOWN_CHANNELS); `statSync` each `<base>/<CHANNEL>/Game.log`; pick the greatest `mtimeMs`; ties keep the first seen (strict `>`, :228), so channel order is the tie-break. `source` = `'channel'` or `'auto-latest'`.
3. else `defaultLogFile()` with `channel:'LIVE'`, `source:'default'`; the poller retries until the file appears.

`KNOWN_CHANNELS = ['HOTFIX','EPTU','PTU','TECH-PREVIEW','LIVE']` (:24). Note: the comment says "ties favour test channels" and the array order does so; LIVE is last.

Install sub-paths under a drive root / Wine `drive_c` (`INSTALL_SUBDIRS`, :27-33), each ending `StarCitizen`, then `/<CHANNEL>/Game.log`:
`Program Files/Roberts Space Industries/StarCitizen`, `Roberts Space Industries/StarCitizen`, `Program Files (x86)/Roberts Space Industries/StarCitizen`, `Games/Roberts Space Industries/StarCitizen`, `Games/StarCitizen/Roberts Space Industries/StarCitizen`.

Per OS (`installBases`, :96-113):
- Windows: every drive `C:\` .. `Z:\` that exists (`driveRoots`, :83-90) x INSTALL_SUBDIRS. Windows default file `C:\Program Files\Roberts Space Industries\StarCitizen\LIVE\Game.log` (:35).
- Linux/macOS: `wineDriveRoots` (:59-80): `~/.wine/drive_c` if present, plus for each Steam root that exists (`~/.steam/steam`, `~/.steam/root`, `~/.local/share/Steam`, `~/.var/app/com.valvesoftware.Steam/.local/share/Steam`, macOS `~/Library/Application Support/Steam`; :40-52) every `steamapps/compatdata/<id>/pfx/drive_c` that exists (`readdirSync` of compatdata, one entry per Proton prefix). Then INSTALL_SUBDIRS under each.
- `extraBases` option is prepended (:111-112).
- Non-Windows default (:115-138): first Steam root's `steamapps/compatdata/starcitizen/pfx/drive_c/Program Files/Roberts Space Industries/StarCitizen/LIVE/Game.log`, else `~/.wine/drive_c/Program Files/Roberts Space Industries/StarCitizen/LIVE/Game.log`.
- `channelFromPath(p)` (:152-160): split on `[\\/]+`; if a `logbackups` segment exists (last, case-insensitive) return the segment before it; else the segment before the last `Game.log`; else null. `logbackupsBeside(file)` = `<dir of file>/logbackups`, or null if the file is already inside `logbackups` (:168-175).
- `discoverGameLogs` (:181-200): every existing `<base>/<channel>/Game.log` (regular files only) with `{file, channel, mtimeMs, size}`, sorted by mtime ascending.

**Known defect, do not copy:** `driveRoots` does a synchronous `existsSync` on 24 drive letters (`C:\`..`Z:\`), and `installBases` expands 24 x 5 sub-paths x 5 channels of sync `statSync`; on a machine with disconnected network or card-reader drives each probe can block for seconds, on the Electron main thread (called from main.js:126, scripts/node.js:139, and again in `discoverCorpusFiles`). In Rust: do discovery on a background task, enumerate drives once (`GetLogicalDrives` bitmask, no probing of absent letters), cache results, never hold the UI/IPC thread, and re-run on a timer or on file-not-found.

## 2. Live tail (LiveRelay.js:10873-10918)

State: `_pos` (bytes consumed), `_ino` (file identity), `_partial` (held-back incomplete tail), poll timer.

`openLog()` (:10873-10879): `stat` the file; `_pos = st.size`, `_ino = st.ino` (start at END of file: only new lines stream live; if missing `_pos=0,_ino=null`); `_partial=''`; schedule the first poll.

`_poll()` every **700 ms**, rescheduled only after the previous poll completes (:10881-10884, 10915), via `setTimeout`, not an interval. Per poll:
1. `stat`; on error (file gone mid-rotation) just reschedule (:10889).
2. Rotation test: `newFile = _ino && st.ino && st.ino !== _ino`; `if (newFile || st.size < _pos)` then `_pos=0; _partial=''` and emit `session:restart`. This catches truncation (size shrinks) and recreation even if the new file has already grown past the old offset. Update `_ino`. On Windows `st.ino` can be 0/unreliable on some filesystems; guard with the `st.ino &&` truthiness test as the JS does, and also compare creation time or first-line header (`Log started on`) as a second signal.
3. `if (st.size <= _pos)` reschedule, no read.
4. Read bytes `[_pos, st.size-1]` fully into a buffer (`encoding utf8`, so a multi-byte char split across chunks is handled by the stream decoder, but a char whose bytes straddle the poll boundary decodes to U+FFFD in JS; Rust should keep the partial as bytes). Then `_pos = st.size`.
5. `lines = (_partial + buf).split(/\r?\n/)`; `_partial = lines.pop()` (the last element, possibly empty or an incomplete line, is held until the next poll). Skip lines where `line.trim()===''`. Each line goes to the parser inside try/catch (a bad line never stops the loop).
6. Durable cursor: `_logCursors[path.resolve(logfile)] = {size: _pos, mtimeMs: st.mtimeMs}` then mark history dirty (flush timer, see store.md). Comment says the cursor is the "last fully consumed byte (exclude partial)" but the code stores `_pos = st.size`, which INCLUDES the held-back partial line. Rust: store `size - partial.len()` (bytes), or the offset of the last newline consumed, so a crash cannot lose a half line. Also keep `_partial` as raw bytes and decode per line.
Stop conditions: status `STOPPED`/`STOPPING` ends the loop (:10882, 10887).

Seed replay (`replayLog`, :10926-10958): for the Live tab, read only the last `SEED_MAX_BYTES = 8 MiB` of the current log (`start = size - maxBytes`, drop the first, probably partial, line, :10941-10947), yield to the event loop every 2000 lines; `maxBytes:0` = unbounded (CLI/tests). Startup order (:13884-13897): (1) `_syncCumulativeHistory()` with `_historyApplyLive=false`; (2) seed replay; (3) `_historyApplyLive=true`; (4) `openLog()`. Live events applied before step 3 never touch history (`_applyHistoryEvent` returns when `_historyApplyLive` is false, :5526), which is what prevents double-counting heat.

## 3. Corpus discovery (logCorpus.js)

Goal: "every Game.log and logbackup this player owns". `discoverCorpusFiles({logfile, extraDirs, extraFiles, repoRoot, includeLiveChannels, ...})` (:368-401) returns an absolute, de-duplicated list, `realpath` applied when the file exists, in this push order: (a) `discoverGameLogs` rows (every channel's live Game.log); (b) every `*.log` found by `findLogs` in each dir of `defaultCorpusDirs`; (c) `extraFiles` (operator-selected files, from persisted settings `corpusFiles`, LiveRelay.js:5429-5434); (d) the explicit `logfile`.
`defaultCorpusDirs` (:310-350), each added only if it exists and not seen (abs path): `<repoRoot>/Gamelogs`; for each install base and each channel (LIVE first, then the rest) `<base>/<CH>/logbackups`; `logbackupsBeside(opts.logfile)`; `logbackupsBeside(row.file)` for every discovered Game.log; then `extraDirs` (persisted `corpusDirs`, "imported dirs", LiveRelay.js:5423-5427). The repo `samples/` directory is deliberately NOT scanned (can be 100 MB+, :326-327).
`findLogs(dir)` (:280-291): recursive `readdirSync(dir, {withFileTypes:true})`, keeps names matching `/\.log$/i`. Backup names look like `Game Build(12269732) 24 Jul 26 (10 33 36).log` (spaces and parentheses, :274). Unreadable dirs are skipped silently.
Reparse override (LiveRelay.js:5276-5293): if `settings.reparse.dirs` is set, ONLY those dirs' logs plus the live `logfile` are used. Sync is skipped entirely in `mode==='server'` or android (`_skipGameLog`, :4909-4911) and when neither `settingsDir` nor `logfile` is set (:5294-5309).
`summarizeCorpus` (:407-471): per file `{path, channel, role(live|backup|corpus), exists, size, mtime, cursorSize, synced, pending}`; `synced = cursor.size===size && cursor.mtimeMs===mtimeMs`; `pending = !cursor || cursor.size < size || cursor.mtimeMs !== mtimeMs`. Live first, then path order.

**Known defect, do not copy:** the recursive `readdirSync` walk (`findLogs`) and `statSync` per candidate run synchronously on the main thread at startup over every channel's `logbackups`, a Windows tree that can hold thousands of files and is a candidate cause of the owner's startup stall on SNOWFLAKE (unconfirmed; no Linux reports, and the drive scan does not exist there). In Rust walk with `walkdir` or `ignore` on a blocking pool, stream results, and let the UI render before the first sync completes.

## 4. Cursor format and archive sync

`log-cursors.json` (path `<settingsDir>/log-cursors.json`, cumulativeHistory.js:451-454) is a flat JSON object:
```
{ "<absolute path, as path.resolve>": { "size": <bytes, number>, "mtimeMs": <float ms since epoch> }, ... }
```
`loadCursors` returns `{}` on any parse error or non-object (:103-111). `saveCursors` writes `<file>.tmp` then `rename` (:113-119). Keys: archive ingest uses `path.resolve(realpath(file))` (`syncFiles` :362 then `ingestFile` :292); the live poller keys by `path.resolve(logfile)` WITHOUT realpath (LiveRelay.js:10911). If the configured path is a symlink, the live and archive cursors diverge and the same bytes can be ingested twice (idempotent ids hide it). Rust: canonicalize everywhere. `mtimeMs` carries a fractional part; round-trip it as f64 or compare with a tolerance, since equality is used (:297).
`ingestFile(file, history, index, cursors)` (cumulativeHistory.js:286-350):
- `stat` fails -> `{changed:false}`.
- `prev = cursors[resolve(file)] || cursors[file]`. `start = 0` if no cursor; `st.size < prev.size` -> `start=0` (rotated/truncated, rescan whole file); `size === prev.size && mtimeMs === prev.mtimeMs` -> skip; else `start = prev.size` (append case). Equal size with different mtime therefore re-reads from `prev.size` (reads nothing new).
- Streams from `start` with readline (`crlfDelay: Infinity`), pausing every `INGEST_YIELD_EVERY = 4000` lines. Note a cursor at a mid-line offset would feed a partial first line; archives are closed files so this is only a risk for the live file.
- Per line: parse, track `handle` (from `player:login`), first `session:start` timestamp, `mission:marker` generator map; call `applyEvent` (see store.md).
- On close: if `start===0`, add one `session` record `id=idFor('session|<abs path>|<sessionTs>|<player>')` and bump `meta.files` when the file had no cursor (:329-340). Cursor set to `{size: st.size, mtimeMs: st.mtimeMs}` taken from the stat BEFORE reading, so bytes appended during the read are re-read next time (safe for idempotent ids).
- On stream error: resolve with the previous cursor (:346-348).
`syncFiles(files, ...)` (:355-387): realpath + dedupe, sort by mtime ascending (oldest first), ingest sequentially, `onProgress` every 10 files. `_syncCumulativeHistory` (LiveRelay.js:5267-5357) then stamps ownership, and only if `changed || lines>0` sets dirty and calls `_flushHistory()`.

**Known defects, do not copy:**
1. Cursors are persisted only inside `_flushHistory` after the ENTIRE archive sync returns (LiveRelay.js:5345-5348, 5251-5260). A crash, quit, or hang during a first sync of hundreds of files loses all cursor progress, so the next start re-reads everything. Rust: persist the cursor in the same SQLite transaction as the rows it covers, per file (or per N lines), so progress is atomic and resumable.
2. `_flushHistory` saves history and cursors in one `try` (:5253-5259): `saveHistory` (write tmp + rename of a multi-MB JSON) runs first; if it throws (AV lock, rename failure on Windows), `saveCursors` never runs and `_historyDirty` stays true, so the live poller's cursor advance is lost and retried forever. Rust: one transaction, never two independent files.
3. Synchronous drive scan and recursive directory walk on the main thread (sections 1 and 3).
4. The live cursor includes the held-back partial line (section 2 step 6).
5. `_markHistoryDirty` is called on every non-empty poll, and `saveHistory` re-serializes the whole history every 2 s while the game is writing (store.md section 7).

## 5. Rust design notes for gc-tail
- API: `locate(opts) -> LogTarget{file, channel, source}`; `discover_corpus(opts) -> impl Stream<PathBuf>`; `Tail::open(path) -> impl Stream<Item=Line>` with the same rotation rules; `read_from(path, offset) -> impl Iterator<Item=(Line, end_offset)>` so callers can commit `end_offset` of the last complete line.
- Detect file change with `notify` plus the 700 ms fallback poll (keep 700 ms as the poll floor; a watcher event may only shorten the latency). Identity = inode on Unix, `(volume serial, file index)` via `GetFileInformationByHandle` on Windows.
- Lines: split on `\n`, strip one trailing `\r`, decode UTF-8 lossily per line; skip lines that are empty after `trim()`.
- Golden tests: replay `tests/relay/fixtures/*.log` through chunked reads with every possible split point (including inside a UTF-8 char and between `\r` and `\n`) and assert identical line sequences; simulate truncate, recreate-with-larger-size (inode change), and partial final line.

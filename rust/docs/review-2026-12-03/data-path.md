# Review: data path (Rust rebuild, commit 9bd3225)

Scope: the parts that read Star Citizen's `Game.log`, turn lines into events and keep history: gc-model, gc-parse, gc-tail, gc-store, gc-core, gc-insights, gc-ledger, gc-perf.

## Summary in plain words

The core reading and saving code is solid. Lines are split correctly, bad or garbled log text does not crash anything, and each save to the history database (SQLite, a single-file database) is all-or-nothing. All tests for these crates pass.

The weak spot is what happens when the game starts a new log, which it does every time it launches (the old `Game.log` moves into the `logbackups` folder). Three problems there:

1. **Lost history (high).** If you close the app while it is still reading the moved log, the rest of that game session is never saved, and later scans skip it. I reproduced this: 2,350 of 2,408 lines were lost.
2. **Double counting (medium).** The app tracks which old logs it has already read in a separate small file, `live-log.json`, outside the database. If that file is lost, or the app is killed at the wrong moment, old logs are read again. Activity counts (the "heat" map) and session counts then go up twice. Reproduced.
3. **Wrong pilot on sessions (medium).** If the app is already running when the game launches, which is the usual case because the app opens at login, the session is saved before the pilot has logged in. It is recorded as pilot "unknown". This skews the per-pilot "sessions" and "deaths per session" figures. Reproduced.

Smaller items: a crash in a feature module (deaths, ledger, shards) would silently stop all history saving, and a few save-on-crash gaps exist in the deaths and ledger files.

Labels: **verified** means I ran something that showed it. **inferred** means I read it from the code but did not run it.

---

## Findings

### 1. Closing the app while it reads a moved log loses the rest of that session for good

- **Severity:** high
- **Where:** `rust/crates/gc-core/src/worker.rs:536-572` (`finish_rotated`), loop at 551-556 and the unconditional `covered.insert` at 566-571
- **What goes wrong:** When the game moves the old log into `logbackups`, the app reads the part of that file it has not stored yet, then marks the file "covered" so later archive scans skip it. The loop stops early when the app is shutting down, or when a read or database write fails. The file is marked covered anyway. The new `Game.log` is then read from its start under the same bookmark (the saved read position, or "cursor"), which overwrites the place where reading stopped. Nothing ever comes back for the unread rest.
- **Scenario:** You play a session with the app closed. Later you launch the game, then open the app and close it again a few seconds later (or Windows shuts down). The app was still reading the previous session's log, and every mission, death and session row after that point never reaches history. A database "busy" error during that read has the same effect. `DECISIONS.md` item 13 notes this step is "not retried", but not that the file is also marked covered, which makes the loss permanent.
- **Evidence: verified.** A scratch test in gc-core (`review-scratch-data/zz_review_stop.rs`, removed from the tree afterwards) does this:
  1. Stores a 2-line log.
  2. Appends 2,350 lines while the app is stopped.
  3. Moves the log into `logbackups` and creates a new `Game.log`.
  4. Starts the core with 50-line batches and shuts it down after 5, 10 or 20 ms, then starts it normally.

  Lines stored came to 58, 108 and 158 of 2,408. With 0 to 2 ms (stopped before the step began) all 2,408 lines were stored. Real logs are many 4,000-line batches long, so the window is real at the default batch size too.
- **Fix options:**
  - (a) Mark the file covered only when the reader reached the end with no failure. Otherwise leave the bookmark inside the moved log, return "not done" from `sync_live` without starting the new file, and let the existing retry timer finish it. **Recommended**, S.
  - (b) Same as (a), plus keep a "settling rotated file X" record so a restart resumes it. S.
  - (c) Instead of marking it covered, give the unread rest to the archive scan under the moved file's own name. That adds a second bookmark scheme. M.

### 2. Rotation bookkeeping lives outside the database: a lost or stale `live-log.json` double counts

- **Severity:** medium
- **Where:**
  - `rust/crates/gc-core/src/worker.rs:116-139` (`Ledger::save`: plain write and rename, no flush to disk, errors only printed)
  - `worker.rs:385-394` (live identity saved only after the whole new-file pass)
  - `worker.rs:73-110` (`Ledger::load`: a missing or unreadable file silently becomes an empty ledger)
- **What goes wrong:** The list of moved logs that were already read through the live bookmark ("covered"), plus the live file's identity, is kept in `live-log.json`, not in the SQLite transaction with the rows. Two paths go wrong:
  - **(i) The file is lost, unreadable or reset.** Every moved log listed as covered is read again from byte 0 under its own name. Records with content-based ids are not duplicated, but activity heat, the line count and session rows (whose ids include the file path) are added again.
  - **(ii) The app dies after the new file's batches are saved but before the final ledger save.** The next start thinks the game started a new log again and re-reads the current `Game.log` from 0. Its heat is counted twice.
- **Evidence: verified** with scratch tests in gc-core (`zz_review_ledger.rs`, `zz_review_crash.rs`, removed afterwards):
  - **(i)** After one rotation the store held heat 20, 2 sessions, 20 lines. A plain restart left it unchanged. A restart after deleting `live-log.json` gave heat 34, 3 sessions, 34 lines.
  - **(ii)** I rebuilt the ledger state as it would be after a kill at that point: old live identity, new file already in the database. After a few more lines were appended, a restart gave heat 38 where 24 was expected. The 14 lines of the new log were counted twice.
- **Fix options:**
  - (a) Move the live identity and the covered list into SQLite tables. Write them in the same transaction as the first batch of the new pass, and in the batch that finishes a moved log. **Recommended**, M.
  - (b) Keep the JSON file, but save the new live identity before starting the new pass and flush it to disk (`sync_all`) before the rename. On load, treat a moved log whose content the live bookmark already passed as covered. S, but leaves edge cases.
  - (c) Make heat idempotent: derive it from stored rows or per-file heat tables, so re-reads cannot inflate it. L.

### 3. Sessions started while the app is running are recorded as pilot "unknown"

- **Severity:** medium
- **Where:**
  - `rust/crates/gc-store/src/lib.rs:330-357`: the session row is written at the first batch that reaches the end of the file for a pass from 0.
  - Together with `rust/crates/gc-core/src/worker.rs:350-382`: the live log is caught up every flush interval, so "end of file" is reached within about a second of the game creating the log.
- **What goes wrong:** The JS writes a file's session row when a whole-file read closes. For a log the game wrote while the Electron app ran, the next start reads the moved log in full, so the pilot handle and start time are known. The Rust app reads the new `Game.log` as it grows. Its first catch-up happens right after the header lines, before the login line, so the session is stored with player `unknown`. It is never corrected: the session is marked done, and the moved log is later marked covered, so it is never read again. The app opens at login by default, so this is the common case. The pilot comparison table counts these sessions under "unknown", so per-pilot "sessions" and "deaths per session" are wrong, and filtering by pilot drops them (`gc-screens-local/src/model.rs:580`). Session ids also differ from what the JS would produce.
- **Evidence: verified.** Scratch test (`zz_review_session.rs`, removed afterwards):
  1. The core runs on one log.
  2. The game "launches": the log is moved, and a new `Game.log` with only its 2 header lines is created.
  3. 1.5 s later the login and the rest of the lines are appended.

  The stored sessions were `player=TestPilot` for the first log and `player=unknown ts=2026-06-17T06:59:00Z` for the new one.
- **Fix options:**
  - (a) For the live log, do not write the session row at end of file. Write it when the pass finishes, meaning when the moved log is settled in `finish_rotated` (include-tail read). Also write it once at shutdown if the handle is known. **Recommended**, S. Must keep the golden archive tests unchanged: archive files still write at end of file.
  - (b) Write it early but upgrade it when the login arrives: delete the `unknown` row, insert the one with the handle, and adjust counters in the same transaction. S-M; the id changes.
  - (c) Write it only once both a `session:start` and a login have been seen, falling back to end of file at rotation. S.

### 4. A crash inside a feature module silently stops all history saving

- **Severity:** low (no crash was found; this is a robustness gap)
- **Where:** `rust/crates/gc-core/src/observe.rs:56-65` (`Observers::feed`), called from `worker.rs:283-289` on the store thread. There is no `catch_unwind` anywhere in the workspace.
- **What goes wrong:** The deaths, shards and ledger modules run on the store thread after each batch. A bug that panics (crashes the thread) on some unexpected log line would end the store thread. History, archive progress and catch-up would then stop for the rest of the run. "historySync" would stay "running", and new-line signals would be dropped quietly (`let _ = worker_tx.send(...)`). The module's lock would also be "poisoned", so that module would be skipped afterwards.
- **Evidence: inferred** from code. I also ran a fuzz test (`zz_review_fuzz.rs` in gc-app, removed afterwards): 38,000 mutated lines (invalid UTF-8, emoji, truncations, stray brackets, huge numbers, CR-only endings) through the parser, store, deaths, shards and ledger observers, including all three replays. **No panic, and sync completed (verified).** So the risk is latent.
- **Fix options:**
  - (a) Wrap each observer call in `std::panic::catch_unwind`, disable that observer, and report it in `historySync.error`. **Recommended**, S.
  - (b) Run observers on their own thread behind a bounded channel. This also keeps slow observers off the ingest path. M.

### 5. The original "rotated log counted twice" fix covers only the followed log

- **Severity:** low (new angle on `DECISIONS.md` item 9)
- **Where:** `rust/crates/gc-core/src/worker.rs:603-648` (`discover`) and `worker.rs:536` (`finish_rotated` runs for the followed log only)
- **What goes wrong:** Archive discovery also reads other channels' `Game.log` (for example PTU, short for Public Test Universe) as role Live. When that channel's game moves its log into its own `logbackups`, the next scan reads the backup in full under its own name. Nothing marks it covered, because only the followed log goes through `finish_rotated`. So heat and the session row for that content are counted again. This is the JS behaviour, so it matches the JS, but item 9 reads as fixed.
- **Evidence: inferred** from code.
- **Fix options:**
  - (a) Apply the same identity and header matching to every Game.log the archive scan tracks. Keep one live identity per channel key; this fits naturally with finding 2 option (a). M.
  - (b) Record it in `DECISIONS.md` as a known limit. S.

### 6. Feature stores can lose recent entries on a crash

- **Severity:** low
- **Where:**
  - `rust/crates/gc-insights/src/journal.rs:56-68` (`append`)
  - `rust/crates/gc-ledger/src/store.rs:31-33` (`SAVE_EVERY` = 2 s)
- **What goes wrong:**
  - **(a) Death and shard journals.** A crash mid-append leaves a line without its newline. The next append continues that line, so the next good entry becomes unreadable and is dropped on load.
  - **(b) Ledger.** It saves at most every 2 s, but the store's bookmark has already moved past those lines. Lines from the last up to 2 s before a crash never reach the ledger, and it does not re-read them. During the first archive scan that can be thousands of lines.
- **Evidence: inferred** from code.
- **Fix options:**
  - (a) On opening a journal, add a newline if the file does not end with one. S.
  - (b) For the ledger, either save at the end of each archive file and on every live change, or store the ledger's own last-seen bookmark per source and replay from it. S-M. Recommended: both small fixes.

### 7. The legacy history import never runs in a real install

- **Severity:** low
- **Where:** `rust/crates/gc-core/src/lib.rs:536-553` (`import_legacy_once` looks for `history.json` in the Rust data folder `GoonCitizen-rs`)
- **What goes wrong:** The Electron app keeps its history in its own data folder (under `stores/gooncitizen/`, per the gc-bridge test). The Rust app never looks there, so the import exists but is never reached. History is rebuilt from the logs still on disk. Anything only in the old `history.json` is not carried over: logs the user deleted, and rows from peers.
- **Evidence: inferred** from code (searched the whole `rust/crates` tree for callers and paths).
- **Fix options:**
  - (a) On first run, if the Rust store is empty, look for the Electron data folder and offer the import. S-M.
  - (b) Document that history is rebuilt from logs. S.

---

## Checked and fine

- **All tests pass (verified).** Ran `cargo test` for gc-model, gc-parse, gc-tail, gc-store, gc-core, gc-insights, gc-ledger and gc-perf.
- **Garbled log input (verified).** The fuzz run in finding 4 had no panic in the parser, store, deaths, shards or ledger. String slicing in the hot paths only cuts at safe ASCII positions (`detector.rs line_time`, ledger token scanning, `feed.rs js_slice`, heat date parsing).
- **Line splitting (read; existing tests).**
  - A Windows line ending (`\r\n`) split across two reads is handled.
  - Only one `\r` is stripped.
  - Overlong lines are capped at 1 MiB (mebibyte), so memory stays bounded.
  - Invalid UTF-8 is replaced, not fatal.
  - The last unfinished line of the live log is held back; the saved position never covers half a line.
  - Closed archive files include their unterminated last line.
- **Database writes (read).** Rows, heat, counters, the per-file bookmark and per-file state are written in one SQLite transaction. A batch that does not start at the stored bookmark is refused. Write-ahead logging (WAL) with `synchronous=NORMAL` keeps the database consistent after power loss; the last batches may roll back and are then re-read.
- **Rotation without interruption (verified).** The existing test `rotated_live_log_is_not_counted_twice` passes, and a plain restart after a rotation changed nothing in my runs.
- **Retry timer arithmetic (read).** It cannot overflow: shifts and multiplications saturate.
- **Windows specifics (read):**
  - Rust opens files with read, write and delete sharing, so the game can still move `Game.log` while the app reads it.
  - File identity uses the volume serial number and file index.
  - Only fixed drives are scanned, once, with no walking of whole drives.
  - The `\\?\` path prefix is stripped from drive paths.
- **Memory caps (read).** The live monitor caps `recent`, the session buckets, the session list and per-mission notifications. The tail channel only carries growth since the last check, and start-up reads at most the last 8 MiB.
- **Shutdown (read).** All threads check the stop flag between batches, the tail thread is woken and joined, and the database reader is closed last.
- **Speed targets (read).** gc-perf checks all four PLAN.md targets per launch, including that no archive file is read on later launches.

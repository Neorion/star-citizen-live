# gc-ledger

Rust port of two optional modules from the fork: the transaction ledger
(`feat/ledger` cc242ee, `docs/LEDGER.md`) and the mining rock-crack
calculator (`feature/mining-calculator` 47def5c).

## Ledger tab

Rebuilds kiosk and terminal spending and earning from `Game.log`: item buys,
commodity buys and sells, refinery orders, with amount, quantity, result and
where it happened. The game keeps no spend history, so this fills the gap.

- Totals: Spent, Earned, Net, Transactions, and net per system. Totals count
  successful rows only.
- Filters: All / Spend / Income, **Include failed**, and a text filter.
- **Copy CSV** and **Export CSV…** (writes `ledger.csv` into a folder you
  pick, never over an existing file). Columns are the JS data model;
  cells that start with `=`, `+`, `-`, `@`, tab or CR are quote-prefixed.
- **Rescan** asks the shell to replay every known log into the ledger
  (`Action::Replay("ledger")`). Rows already on record are kept.
- **name it** on a place that is not exact saves your name for that id; it
  then counts as exact on every matching row.
- Times are shown as logged (UTC). The JS showed local time.

Data: `data_dir/ledger/ledger.json` (rows, harvested commodity names, your
corrections). Written atomically, at most every 2 seconds while playing,
once at the end of a rescan and at shutdown. Local only. To delete it, close
the app and delete the folder; a Rescan rebuilds the rows, but not your names.

## Verified and inferred

- **Rows are inferred** from request lines in your own log. The amount is
  what the shop was asked for.
- Line shapes: the item buy (kiosk and standard), commodity buy and sell
  request lines, the kiosk outcome line and the kiosk location line were
  verified by the JS author on real logs (2026-10-08). Not verified: the
  refinery order line, the standard-path outcome line, the commodity-name
  hint. Rows from an unverified shape show **unverified shape**.
- Result: a request is paired with the next outcome line in arrival order.
  A request with no answer when its file ends becomes `Unknown`; more than
  200 open live requests push the oldest out as `Unknown`.
- Where: the shop name in the log is reused at every outlet, so the place is
  the kiosk opened just before. `exact` = one seed place or your name;
  `inferred` = every candidate listed, "(unconfirmed)"; `unresolved` = the
  raw id. The wiki-catalog fallback of the JS is not ported yet.
- Tested here (placeholder lines, not real logs): parsing, pairing, context
  isolation between live, archive and replay, persistence, CSV, the screens,
  and a run on a real gc-core over temp logs.
- Inferred, not tested on a real PC: when the core's backfill pauses inside
  a file for more than 5 seconds, that file's open requests are closed as
  `Unknown` early (a Rescan fixes them).

## Privacy

Stored: time, amount, quantity, item class or commodity id, shop and kiosk
ids, location id, result, the log file's name, your corrections. Not stored:
raw lines, file paths or the player handle (not even in memory).

## Mining tab

Pick a ship, its heads, modules and gadget, type the rock's mass,
resistance and instability, and see whether it cracks, at what throttle,
which fewest heads suffice, and which gadget or unfired consumable would tip
it. Community model (`P_need = 0.2 × mass ÷ (1 − effective resistance)`),
not published by CIG. Item stats: the fork's baked Star Citizen 4.10.1
snapshot (Star Citizen Wiki and UEX), credited on the tab. The loadout is
kept in prefs (`mining.v1`).

## Routes not ported (need gc-server rows)

`GET /ledger`, `GET /ledger/summary`, `GET /ledger/stats`,
`GET /ledger/export.csv`, `POST /ledger/ingest`, `POST /ledger/action`
(each also without the `/services/star-citizen` prefix), and
`GET /services/star-citizen/mining/reference`, `GET /mining` (page). The
pure parts (paging, limits, action checks, origin check) are in `src/http.rs`.

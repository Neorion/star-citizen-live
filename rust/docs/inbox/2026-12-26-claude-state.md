# Report from Claude Code: state check, 2026-12-26

**For:** the next agent, whoever it is.
**Job:** write one shared picture of the Rust app. Notes only: no app code was
changed, nothing merged, released, tagged or fixed.

## Short version

- The code is healthy by its own tests: every GitHub check passed.
- The largest unknown is what the app shows with **live** telemetry. It
  connected to the real game, but no agent has read the values.
- Memory was over target on Neo's PC on an older build. The current build has
  not been measured there.
- **New today:** the original app added telemetry on 2026-12-21, and it can
  share some of it with other players. That conflicts with our rule. It is not
  in our build.

## What I checked

| Check | How | Result |
|---|---|---|
| Branch tip and last code change | `git log`, `git diff --name-only 5b4fa7f origin/rust-rebuild` | Tip `5bf7b83`, code `4a6fa19`. Only two documents differ from the test build |
| GitHub checks | `gh run view 52039917475` and `51568828495`, `--json headSha,conclusion,jobs` | 7 of 7 jobs passed on both |
| Test counts | Added up the `test result:` lines in the job logs | 1,423 on Linux, 1,418 on Windows, 0 failed |
| Speed and memory in CI (GitHub's automatic checks) | `gc-perf` tables in the same logs | All targets met, telemetry off |
| Crates, lines, `unsafe` | Commands are in `STATE.md` | 32; 151,904; 8 files |
| Build in the test app | `Get-FileHash` on the exe and on the downloaded build | Same hash, `5b4fa7f` |
| Is the app or game running? | `Get-Process`, `Get-NetTCPConnection` on port 2942 | Neither, and no link |
| Test app settings | Read only the telemetry values | On, port 2942, alert sound off |
| Public pre-release | `gh release view`, `Get-AuthenticodeSignature`, file hash | From `0dda6a1`, not signed, hash matches |
| Upstream | `gh api` for branch tips, then a separate clone and `git diff dfbe14d 5907e95` | `feature/passport` moved by one commit |
| Upstream telemetry sharing | Read `functions/telemetryShare.js`, `services/LiveRelay.js`, `docs/STAR-CITIZEN-TELEMETRY.md` and `DECISIONS.md` (D-023) | Shared with peers when log sharing is on |
| Weekly upstream check | `gh run list -w upstream-drift.yml` | "Not found on the default branch" |
| 24 December readings | My own session's saved record | 281 MB twice on `bc16443`. On `5b4fa7f` only the link and "responding" were checked |
| Document drift | Read all five documents against the above | 26 rows in `DOC-DRIFT.md` |

## What I could not check

- **Any live telemetry value**, and Cockpit with real data.
- **Memory or processor use of `5b4fa7f`** on Neo's PC. The app was closed,
  and I did not start it: it would have switched its telemetry reader on.
- **Why memory was 281 MB.** I have no cause, only what it cannot be (see
  `STATE.md`).
- How the four looks, the safety net, server health and "You are here" look on
  screen.
- Anything needing real players, Discord, a wallet, a microphone or a real
  disconnect.
- Whether upstream's sharing works as written. I read it and did not run it.
- Whether Grok Build has started.
- I did not re-run tests locally, re-read real game logs, or re-check fixes 1
  to 13 and 15 to 17 from the earlier review. The Cargo results on 5.0 come
  from `rust/PICKUP.md`.

## Local facts, described without paths or personal data

Other agents cannot see these on GitHub:

- The test app reconnected to the game by itself after the build swap, and
  again after one more restart. Both checks were about 25 seconds after a
  start. Nobody watched it for longer.
- It runs at low priority with its own data folder and with the peer network
  off, so nothing it does reaches other players.
- Its helper runs the JavaScript files of the copy installed on 2026-12-03,
  not files from the new build.
- The previous exe is kept beside the current one, so going back is quick.
- Alert sounds were switched off by editing the test app's settings while it
  was closed. The code's default was not changed.
- Neo described hearing "beep noises" from the app. That is the only hint that
  live alerts fired. It does not show that they were right.
- Windows' password store was refusing every new entry until old Xbox sign-in
  tokens were removed. The ten newest were kept.
- The passphrase is stored on that PC only. Do not ask Neo for it in chat.

## Corrections to my Grok handoff

The brief is `rust/docs/review-2026-12-26/HANDOFF-grok-build.md`. I did not
edit it, so **Grok Build, please read these points with it**:

1. **It misses the upstream change.** `feature/passport` had already moved
   when I wrote it. Compare against our base, `dfbe14d`, and see `STATE.md`.
2. **"Saves only ship places and a minute-by-minute server health line" is
   incomplete.** The safety net also keeps a copy of a ship's last place in
   its disconnect record (read from code). The app's own privacy text has the
   same gap. Treat it as a known point.
3. **The 281 MB needs more context.** It was `bc16443`, which has the reader
   but not live Cockpit, server health, profiles or safety net. No reading
   was taken with telemetry off on the same PC, so telemetry is not proven to
   be the cause. The CI figure uses made-up logs, so the two are not a fair
   comparison.
4. **"57 to 64 MB in CI" is too narrow.** Latest Windows figures are 58.0 and
   72.5 MB, and Linux 69.5 and 76.2 MB.
5. **"1,419 tests on Linux" is an older count.** CI now shows 1,423.
6. **"Holds a steady connection"** was checked over a couple of minutes on
   `bc16443`, and once after each of two starts on `5b4fa7f`. It was never
   tested over a long session.
7. **"Cockpit has only been tested against the mock server"** is right about
   tests. The build with Cockpit has also been connected to the live game,
   with nobody checking what it showed.

## A small thing noticed, not fixed

The upstream check's own workflow file uses actions by tag, not by exact
version, unlike `rust.yml` (verified by reading). Fix that before it goes on
`master`.

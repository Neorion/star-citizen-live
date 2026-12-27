# State of `rust-rebuild`, 2026-12-26

One current picture, checked by Claude Code on 2026-12-26 (local time; some
GitHub times read 2026-12-27 because they are in UTC).

**Verified** means a command, a test or a person's own look showed it.
**Inferred** means read from code, worked out, or reported by someone.

## Commits and builds

| What | Value | Basis |
|---|---|---|
| Tip of `rust-rebuild` | `aec1d59` (documents only). The 2026-12-26 state check was on `5bf7b83`; `aec1d59` added the shared notes | Verified 2026-12-26, by `git log -1` on the clone |
| Last commit that changed code | `4a6fa19` (2026-12-24) | Verified |
| Newest build tested by hand | `5b4fa7f`: same code as `4a6fa19` and `5bf7b83` | Verified |
| Build in the Windows test app | `5b4fa7f` | Verified today: the exe's SHA-256 hash equals the downloaded GitHub build |
| Is the test app running? | No. Neither the app nor the game was running at the check | Verified |

```
git fetch origin && git log --oneline -12 origin/rust-rebuild
git log -1 --format='%h %ad %s' -- rust ':!rust/docs' ':!rust/*.md'
git diff --name-only 5b4fa7f origin/rust-rebuild     # two .md files only
```

## Size

| Count | Value | Command (Bash, from the repository root) |
|---|---|---|
| Crates (Rust packages) | 32 | `ls -d rust/crates/*/ \| wc -l` |
| Rust lines, blanks and comments included | 151,904 in 428 files | `git ls-files 'rust/*.rs' \| tr '\n' '\0' \| xargs -0 cat \| wc -l` |
| Tests that ran and passed, Linux | 1,423 (0 failed, 9 skipped) | below |
| Tests that ran and passed, Windows | 1,418 (0 failed, 8 skipped) | below |

The test counts are the sum of the `test result:` lines in each test job of
run 52039917475. The Linux job also runs one skipped test on its own later
(two-way voice with Chrome), so a few figures overlap; do not compare the two
systems test by test.

```
gh run view 52039917475 -R Neorion/star-citizen-live --log > ci.log
grep -F 'test (ubuntu-latest)' ci.log | grep -oE 'test result: .*' \
  | awk '{p+=$4;f+=$6;i+=$8} END{print p,f,i}'
```

## Latest CI (Continuous Integration, GitHub's automatic checks)

Run **52039917475** on `5bf7b83`: all passed (verified).

| Job | Result |
|---|---|
| `golden-fresh` (sample files still match) | success |
| `test (ubuntu-latest)`: format, lint, tests | success |
| `test (windows-latest)`: format, lint, tests | success |
| `perf (ubuntu-latest, 2GiB, gc-app)` | success |
| `perf (windows-latest, 4GiB, gc-app.exe)` | success |
| `windows-exe` | success |
| `windows-msi` (build, install, upgrade, uninstall) | success |

Run 51568828495, on the test app's commit `5b4fa7f`, also passed all seven.

```
gh run view 52039917475 -R Neorion/star-citizen-live --json headSha,conclusion,jobs
```

## Files that contain `unsafe`

`unsafe` is Rust's marker for code the compiler cannot check. 8 files, 20
lines (verified). All of it is code that talks to the operating system
(verified by reading the matching lines, not a safety review).

```
git grep -lw unsafe -- 'rust/*.rs'     # files
git grep -nw unsafe -- 'rust/*.rs'     # lines
```

| File (under `rust/crates/`) | Lines |
|---|---|
| `gc-app/src/perf/procstat.rs` | 1 |
| `gc-bridge/src/process.rs` | 2 |
| `gc-capture/src/win.rs` | 1 |
| `gc-core/src/time.rs` | 2 |
| `gc-ptt/src/os.rs` | 8 |
| `gc-tail/src/ident.rs` | 2 |
| `gc-tail/src/locate.rs` | 2 |
| `gc-update/src/priority.rs` | 2 |

## What is built

"Tests" means automated tests pass in CI. The last column is about a person
or agent looking at it in the real app on Windows.

| Part | What it is | Tests | Seen in the running Windows app |
|---|---|---|---|
| Cargo | Hauling board with four views, load plan, travel times, screenshot reader | Yes | Tab seen on `57c44f5`; details below |
| Telemetry reader | Reads the game's official local feed, off by default | Yes, against the mock server from CIG (Cloud Imperium Games, the game's maker) | Connected on `bc16443` and `5b4fa7f`; values not read by an agent |
| Cockpit | Ship, shields, fuel, vitals, alerts, where ships were left | Yes, same mock server | Tab seen on `57c44f5` with telemetry off. Never seen by an agent with live values |
| Safety net | What was at risk when the game dropped you | Yes | No. No real disconnect has tested it |
| Overlay | Small window over the game: your stats, your group, tracked contract | Yes | Not recorded for a current build |
| UI (user interface) profiles | Clean, Flight Deck, Hologram, Bridge | Yes | No. Not timed on Neo's PC |
| Voice | Group voice and push-to-talk | Yes, with fake sound devices, plus headless Chrome | No real microphone or second player |
| Fabric sidecar | The original JavaScript for groups, chat, contracts and wallet, run as a helper | Yes. Many routes also tried on the real helper with the peer network off | Runs in the test app with the peer network off. No real peers, Discord or wallet |

## What has been seen on screen, and on which build

| Build | What | Who and basis |
|---|---|---|
| `57c44f5` (2026-12-22) | Home, Cockpit, Deaths, Stability, Map, Cargo, Game contracts, with real logs | An agent looked (verified then, from `HANDOFF.md`) |
| `57c44f5` | **Not** looked at: Ledger, Fleets, Mining, Network, Quiet servers, Settings | Same |
| Development copy, 2026-12-23 | "Where you left your ships", from the log, telemetry off. Three ships caught | An agent looked (verified then, from `rust/PICKUP.md`). Exact commit not recorded |
| `bc16443` (2026-12-24) | Settings > Game telemetry, including the error 8 message | Neo's screenshot |
| `5b4fa7f` (2026-12-24) | Window open, responding, link to the game held | Checked from outside only. **No agent has looked at its screens** |

`5b4fa7f` holds work newer than `57c44f5` that no agent has seen on screen:
Cargo "You are here", the new drop-off names, server health, the tracked
contract on the overlay, the four profiles and the safety net.

## Memory and processor use

| Where | Build | Telemetry | Launch to live feed | Memory | Processor |
|---|---|---|---|---|---|
| CI Windows, 4 GiB of made-up logs | `5bf7b83` | Off | 0.49 and 0.44 s | 72.5 and 58.0 MB | 0.00 % idle |
| CI Windows, same | `5b4fa7f` | Off | 0.72 and 0.68 s | 62.1 and 60.6 MB | 0.01 and 0.02 % idle |
| CI Linux, 2 GiB of made-up logs | `5bf7b83` | Off | 0.47 and 0.52 s | 76.2 and 69.5 MB | 0.01 % idle |
| CI Linux, same | `5b4fa7f` | Off | 0.41 and 0.50 s | 72.6 and 69.2 MB | 0.01 % idle |
| **Neo's PC, game running** | **`bc16443`** | **On, connected** | Not measured | **281 MB** | 0.4 to 0.5 % of one core |
| Neo's PC | `5b4fa7f` (**current test build**) | On, connected | **Not measured** | **Not measured** | **Not measured** |

All CI figures are verified from the logs; each pair is two launches. The
target is under 150 MB while playing.

About the 281 MB (verified, two readings about a minute apart, one session):

- It is over the target. **The cause is not known.**
- Telemetry is not proven to be the cause. That PC also has real logs, a real
  history and a real window, which the CI test does not. No reading was taken
  with telemetry off on the same PC.
- `bc16443` has the reader but **not** the new live Cockpit, server health,
  profiles or safety net. So those cannot be the cause, and could add more.
- Both figures are the Windows "working set" of `gc-app` alone, without the
  Node helper.

**The check that would settle it:** on the current build and the same PC,
read memory with telemetry off, then on, then after an hour. It needs Neo's
go-ahead, because it uses their live app and game.

## Telemetry

| Question | Answer | Basis |
|---|---|---|
| Did the app connect to the real game? | Yes, on `bc16443`, and again on `5b4fa7f` after the swap and after one more restart (2026-12-24) | Verified: open link to `127.0.0.1:2942` |
| Is it connected now? | No. App and game are closed | Verified 2026-12-26 |
| How long was it held on `5b4fa7f`? | Not measured. Each check was about 25 s after a start | Verified that no longer check was made |
| Has an agent read the values? | **No.** Not the Settings preview, not Cockpit | Verified |
| Did live data reach the alerts? | Probably. Neo asked for "the beep noises" to be turned off after `5b4fa7f` started, and Cockpit alerts are the app's only beeps outside voice | Inferred. Which alert, and whether it was right, is unknown |
| Alert sounds | Off in the test app at Neo's request. The default in the code is on | Verified |
| Where is the passphrase? | Windows Credential Manager, not a file. Neo typed it | Verified 2026-12-24 |
| Keychain error 8 | Windows refused every new entry, ours and a plain test. Saving worked after old Xbox sign-in tokens were removed, with Neo's yes | Verified. "The store was full" is inferred |
| If the keychain refuses again | The app shows the raw error. There is no fallback | Verified in code |
| Support and privacy contact | **Not set.** `gc_telemetry::CONTACT` is `None` | Verified in code |

**A gap in the privacy text (inferred, read from code):** the app says "Two
things are saved": where each ship was left, and server health. The newer
safety net also copies a ship's last place, which can come from telemetry,
into its own file of the last 20 disconnects. It stays on the PC, but the
text does not mention it. See `gc-app/src/safety_net.rs` (`with_spot`) and
`gc-telemetry/src/lib.rs` (`EXPLANATION`).

## Cargo

"Lines verified on 5.0" means the game's log lines were read correctly on
real Star Citizen 5.0 logs (18 logs, build 13468618, 2026-12-23): 20 accepted
contracts, 24 delivery lines, 123 objective states, 860 markers and 10
endings. The source is `rust/PICKUP.md`; it was not re-run today.

| Part | Built | On 5.0 |
|---|---|---|
| Fly view | Yes | The lines behind it are verified. A full run followed on screen is not recorded |
| Plan view | Yes | Same |
| By location | Yes | Same. Drop-offs the log does not name use the contract title, always **inferred** |
| Load plan (3D) | Yes | **Inferred.** Layouts are marked "not checked in game". Railen and Hull B are rough guesses, and 5.0 changed the Galaxy and Liberator |
| Suggest order | Yes | **Inferred.** It uses learned flight times. Quantum travel lines read on 5.0 build 13119881, but no trip was in the first 13468618 check |
| Screenshot reader | Yes | **Not tested on 5.0.** Needs one 5.0 contract screenshot |
| "You are here" | Yes | **Not verified.** Needs live telemetry; tested with made-up places |
| Tracked contract on the overlay | Yes | **Not verified.** Needs live telemetry; tested on the mock server |
| Freight elevator lines | Not connected | Open questions in `rust/docs/cargo-load-planner.md` |

## Upstream (the original JavaScript app)

Read only. Nothing was merged.

| Item | Value | Basis |
|---|---|---|
| Our last sync | `dfbe14d` of `GoonCitizen` `feature/passport` (committed 2026-11-20, synced 2026-12-03) | Verified, `rust/UPSTREAM.md` |
| `feature/passport` now | **Moved.** One new commit, `5907e95`, "Telemetry and first-time setup" (2026-12-21) | Verified |
| Size of that commit | 178 files, about 16,400 lines added and 4,700 removed | Verified |
| It also asks for | Node 26.15.1 (we ship 26.13.0), and `feature/bindings` branches of three Fabric packages | Verified |
| `master`, `feature/rsi` | `be749d8`, `b9c88e6`. Both older than our base | Verified |

```
git ls-remote https://github.com/GoonCitizen/star-citizen-live.git refs/heads/feature/passport
git log --oneline dfbe14d..5907e95      # in a separate clone
git diff --shortstat dfbe14d 5907e95
```

### Telemetry sharing: upstream now differs from our rule

**Our rule:** telemetry stays on this PC. Tests keep it out of the web
server, Fabric, voice and group code.

**Upstream `5907e95`:** if a player sets up telemetry **and** turns on log
sharing (with everyone or with a chosen peer), events made from telemetry are
sent to peers, and peers keep them. (Verified by reading the code and its
document; not run.)

- Sent: player name, ship, places, quantum destination, jurisdiction,
  CrimeStat, aUEC (in-game money) changes, tracked contract, and events such
  as spawn and death.
- Not sent: positions, vitals, ship systems, the passphrase.
- Turning sharing on also sends up to 1,000 events already recorded.
- The passphrase is kept in a file. Ours is in the Windows keychain.
- Upstream's own notes (decision D-023, marked "Proposed") say this "goes
  beyond" section 5 of the game maker's developer terms, which forbid pooling
  telemetry across players.

**Today our build is not affected:** the JavaScript we ship is `dfbe14d`,
which has no telemetry code (verified: no such file outside `rust/`).

**After a sync it would matter (inferred):** the new code starts in every
mode except server and Android, so our helper would carry it. It would still
need its own consent and passphrase. A peer's telemetry events could also
reach our app. Settle this before any sync; see `OPEN.md`.

## Public pre-release

| Item | Value | Basis |
|---|---|---|
| Name | "GoonCitizen (Rust) 0.1.0 test build, 2026-12-19" | Verified |
| Tag | `rust-v0.1.0-pre.20261219` | Verified |
| Commit | `0dda6a1` | Verified |
| Installer | `GoonCitizen-rs-0.1.0-x64.msi` (MSI, Microsoft Installer package), **not signed** | Verified: Windows reports `NotSigned` on a copy whose SHA-256 matches GitHub's |
| Behind the current code | 40 commits. It has no telemetry, Cockpit, profiles or safety net | Verified |

```
gh release view rust-v0.1.0-pre.20261219 -R Neorion/star-citizen-live
git rev-list --count 0dda6a1..5b4fa7f
```

## Original ship model specs

| Item | Value | Basis |
|---|---|---|
| Specs | `rust/docs/models/`: rules, standard, agent prompt, roster, 182 ship sheets | Verified: files written 2026-12-26 |
| Models drawn | None | Verified: no `.glb` or schematic output in the spec pack |
| App viewer | The Load plan still draws grids with its own painter. It does not load a model file | Verified by reading `gc-cargo` |
| Wiki list used for facts | 311 vehicle records, version `4.10.3-LIVE.13165946`. 5.0 is not in that list | Verified: API pages read 2026-12-26 |
| Kept for specs | 297 after leaving out 9 power suits, 4 showroom copies, and the in-concept Javelin. Plus 5 ships named in the app as new in 5.0 | Verified from the saved list and `gc-cargo` |
| Sheets | 182, after grouping paint and collector copies that share a size | Inferred grouping rule, counted from the sheets |

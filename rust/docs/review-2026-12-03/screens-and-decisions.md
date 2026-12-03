# Review: app shell, screens, parity with Electron, and the open decisions

Reviewed: `rust-rebuild` at commit 9bd3225 (frozen checkout). Reviewer slice: the app window and its screens (`gc-app`, `gc-screen`, `gc-screens-*`, `gc-overlay`, `gc-ui-kit`), feature parity with the Electron app, and options for Neo's open decisions.

Labels: **verified** means a test I wrote and ran showed it. **Inferred** means I read it in the code and did not run it. My probe tests lived only in a scratch copy outside the repository (not committed). Nothing in the repository was changed.

## Summary in plain words

The screens are solid. Slow work (file reads, key encryption, network calls to the sidecar) runs off the thread that draws the window. The window does not redraw when nothing is happening, and I found no crash paths in the screen code. The problems are about behaviour:

1. **One slow answer from the sidecar throws the player off the screen they are on.** The sidecar is the background Node.js program that runs the Fabric peer network. If it misses a single 5-second health check, every Fabric tab (Chat, Groups, Wallet, Contracts and others) disappears and the player lands on Home. When the sidecar answers again, they stay on Home. This is most likely on the slow PC this rebuild is meant to fix (verified by test).
2. **Some screens stop refreshing while nobody touches the window:** the notifications bell, the mission-broadcast banner, Network > Peers and Messages, Wallet, presence and the Files list. Chat does refresh (verified by test).
3. **In Chat, the message box loses the cursor after each Enter**, so the player has to click it again before typing the next message (verified by test).
4. **Smaller issues:**
   - The overlay can forget where it was moved.
   - A new game-log path waits for a restart without saying how to restart.
   - Some keyboard and screen-reader gaps.
   - One rare way for sidecar requests to stall.

**Parity with Electron.** The biggest gaps a player would notice:

- **Group voice and push-to-talk** are missing.
- **The in-game overlay is different.** Electron's shows the player's group (who is online, their ship and location, and voice). Rust's shows the player's own kills, deaths and missions.
- **The app quits when the window is closed.** Electron has a system-tray icon and hides to it.
- **Identity auto-lock after idle** is missing.
- **Smaller gaps:** some chat and group sub-features and the Discord bot setup.

Everything else in Electron's screen list has a Rust screen.

**Decisions.** Recommendations for the five that are still open:

1. Run the two measurement scripts on Neo's own PC before deciding anything else.
2. Look and feel: keep the overlay opacity slider, but default it to Electron's look. Approve the narrow contract-signing route. Group the 14 tabs.
3. Ask Eric to tag the Fabric commits the app depends on (pins them), and add a weekly "can we still fetch them" check.
4. Keep the release key offline on Neo's machine, and publish on the fork's GitHub Releases only when he says.
5. Run beside Electron with the Rust app's Fabric peer switched off until voice, tray and the group overlay exist. By default, the Fabric peer should only make outgoing connections.

## Findings (most severe first)

### 1. A single missed sidecar health check hides every Fabric tab and moves the player to Home, and they are not returned afterwards

- **Severity:** high
- **Where:**
  - `rust/crates/gc-app/src/runtime.rs:530-533`: the health check sends "not healthy" on the first miss.
  - `rust/crates/gc-app/src/shell.rs:455`: gates the tabs on the latest check.
  - `rust/crates/gc-app/src/shell.rs:887-896` (`fix_selection`): picks the first tab and clears open pages.

**What goes wrong.** The app asks the sidecar "are you OK?" every 5 seconds, with a 10-second timeout. One missed answer marks the sidecar as down. Every Chat, Groups, Wallet, Contracts, Fleets, Map and Files tab then vanishes. The player is moved to Home, and any open detail page (a group, a profile, a contract) is closed.

**Scenario.** On the slow PC, Star Citizen is loading and the sidecar runs at low priority. One health answer takes longer than 10 seconds. The player was reading a group page, and is suddenly on Home. Five seconds later the tabs come back, but the player stays on Home.

The supervisor in `gc-bridge` already waits for 3 misses before restarting the sidecar (`gc-bridge/src/config.rs:81`). The window reacts to the first one.

**Evidence: verified.** A probe test (`review_one_failed_health_check_kicks_user_off_fabric_tab_and_page`) does the following:

1. Opens Groups.
2. Sends one `Health(false)` and then `Health(true)`.

The selected tab is `home` during the blip and still `home` after recovery. An existing test (`hidden_selected_tab_falls_back_to_first`) shows the fall-back is intended; the trigger on a single miss is the problem.

**Fix options:**

- (a) Report "down" only after 2–3 misses in a row, matching gc-bridge. Size S.
- (b) While the sidecar is reconnecting, keep the tab and pages and show a "Reconnecting…" notice instead of hiding them. Hide only when the sidecar has really stopped. Size S–M.
- (c) Remember the tab the player chose and return to it when it becomes available again. Size S.

**Recommendation:** (a) plus (c) now, which is small and safe. Then (b).

### 2. Sidecar screens stop refreshing while the window is idle

- **Severity:** medium
- **Where:**
  - `rust/crates/gc-screen/src/remote.rs:257-281` (`Poller::tick` never schedules the next redraw).
  - Callers that also don't schedule one:
    - `gc-screens-identity/src/notifications.rs:138, 229, 501` (bell, mission-broadcast banner, inbox)
    - `network.rs:93-94, 299` (Peers, Messages)
    - `wallet.rs:506-512`
    - `identity.rs:64, 233, 771`
    - `gc-screens-fleets/src/fleet.rs:1250-1251` (presence)
    - `gc-screens-files/src/files_tab.rs:297`
  - The social screens do it correctly through `gc-screens-social/src/util.rs:214-218`.

**What goes wrong.** These screens re-ask the sidecar "every N seconds", but only when the window happens to redraw. Nothing asks for a redraw when N seconds are up. While the game is writing its log, redraws happen anyway because each log line wakes the window. When the log is quiet (game closed, or long periods with nothing logged), the bell count, a new mission broadcast, the peer list and the wallet balance stay frozen until the mouse moves over the window.

**Scenario.** The player has the app open on a second monitor between sessions. A group mate posts a mission broadcast. The banner does not appear until the player touches the window.

**Evidence: verified.** Probe tests in `gc-screens-identity` render the bell and Network > Peers, let the first answer arrive, then read egui's "next redraw" value. It was "never" for both. The same probe on Chat showed a redraw scheduled in 2.75 s.

**Fix options:**

- (a) Have `Poller::tick` take the egui context and schedule a redraw for its next due time, as the social helper does. One change in `gc-screen` covers every screen. Size S.
- (b) Add the social `util::tick` call to each listed screen. Size S, but easy to forget on new screens.

**Recommendation:** (a). It costs one redraw per interval, and only while the screen is shown, so idle processor use stays near zero.

### 3. The chat message box loses the cursor after pressing Enter

- **Severity:** medium (player-visible, every message)
- **Where:**
  - `rust/crates/gc-screens-social/src/chat.rs:736-748`
  - Same pattern at `dock.rs:271` (inferred) and `onboarding.rs:465`.

**What goes wrong.** egui's single-line text box gives up keyboard focus when Enter is pressed. The code sends on Enter but never puts the focus back. To send a second message, the player has to click the box again. Electron's chat input keeps the cursor.

**Evidence: verified.** The probe test `review_chat_schedules_repaint_and_composer_focus_after_enter` does the following:

1. Focuses the box and types "hello".
2. Presses Enter. The message is posted and the draft cleared.
3. Reads the focused widget: it is `None`.

**Fix options:**

- (a) After a send triggered by Enter, call `request_focus()` on the box. Do the same in the dock. Size S.
- (b) Make Enter send without leaving the box, using egui's `return_key` handling. Size S.

**Recommendation:** (a), with a test.

### 4. Moving the overlay and then leaving edit mode from Settings loses the new position

- **Severity:** low
- **Where:**
  - `rust/crates/gc-app/src/shell.rs:811-816`: the position is saved only on the overlay's own "Done".
  - `shell.rs:1464-1473`: the Settings checkbox calls `set_overlay_interactive(false)` without saving.

**What goes wrong.** The player ticks "Edit mode", drags the overlay, then unticks the box in Settings. The overlay stays where it is for this session, but at the next launch it is back in the old spot.

**Evidence: inferred** (read; not run, because the overlay needs a real second window).

**Fix options:**

- (a) Save `outer_pos` whenever edit mode turns off, whatever turned it off. Size S.
- (b) Save on every drag end. Size S.

**Recommendation:** (a).

### 5. A new Game.log path applies only after a restart, and the app gives no restart button

- **Severity:** low
- **Where:** `rust/crates/gc-app/src/shell.rs:762-766`, `:1355-1358`.

**What goes wrong.** A player whose log was not found picks it by hand. All they see is a toast, "applies at the next start". Nothing restarts and the header still says "Log: not found", so they may think it failed.

**Evidence: inferred** (read).

**Fix options:**

- (a) Add a "Restart now" button next to the message. Size S.
- (b) Switch the log follower to the new path while running. Size M: needs a gc-core change.

**Recommendation:** (a) now, (b) later.

### 6. Keyboard and screen-reader gaps in the design kit

- **Severity:** low
- **Where:**
  - `rust/crates/gc-ui-kit/src/widgets/tabs.rs:29-59`: no focus outline.
  - `widgets/table.rs:317`: rows are clickable but have no accessible name and no focus outline.
  - `gc-app/src/shell.rs:1039-1047`: Back is mouse only.
  - `theme.rs:37` (`FAINT`), used for chat times at `chat.rs:544`.

**What goes wrong:**

- A keyboard user can Tab onto the top tabs and table rows but cannot see where they are.
- A screen reader announces table rows with no text.
- There is no Escape or Alt+Left shortcut for Back on detail pages.
- `FAINT` text on the page background has a contrast of about 3.5 to 1, below the usual 4.5 to 1 for small text. `DIM` is 4.8 and `MUTED` 6.4.

The good news:

- The accessibility bridge (AccessKit) is switched on.
- Buttons have focus outlines and names (`button.rs:65-75`).
- The Settings window closes on Escape.

**Evidence:** contrast **verified** (computed from the theme colours). The rest is **inferred** (read).

**Fix options:**

- (a) Add a focus outline and a name to tabs and rows. Size S.
- (b) Make Escape or Alt+Left act as Back. Size S.
- (c) Raise `FAINT` to at least the `DIM` level for text. Size S.

**Recommendation:** all three; together about a day.

### 7. A filter or address change can briefly show the previous answer

- **Severity:** low
- **Where:**
  - `rust/crates/gc-screen/src/remote.rs:242-248` (`set_path` keeps the request already in flight).
  - Users: `gc-screens-identity/src/wallet.rs:150-161` (new receive address, a different identity), `network.rs:298`.

**What goes wrong.** When a screen changes what it is asking for while an answer is still on its way, the old answer is shown under the new heading until the next fetch. Example: press "new address" in Wallet and the previous address can appear for one round trip.

**Evidence: inferred** (read).

**Fix options:**

- (a) Drop the request in flight when the path changes. Size S.

**Recommendation:** (a).

### 8. Two shared request lanes: two large uploads can stall every sidecar screen

- **Severity:** low
- **Where:**
  - `rust/crates/gc-app/src/runtime.rs:289-296` (`Remote::new(..., 2)`).
  - `gc-bridge/src/client.rs:109-121`: a 32 MiB upload gets about 3 minutes.

**What goes wrong.** All screens share two worker threads for sidecar calls. One large file upload occupies one of them for minutes. A second one would leave Chat, presence and the rest waiting until they finish.

**Evidence: inferred** (read).

**Fix options:**

- (a) Send uploads on their own thread. Size S.
- (b) Raise the worker count to 4. Size S, but only makes it less likely.

**Recommendation:** (a).

## Parity with the Electron app

Sources:

- A grep-based inventory of `components/*.js`, `main.js` and `assets/overlay.html` against `rust/crates`.
- My own spot checks of the rows marked ✓:
  - Voice: only a "not ported" comment at `gc-screens-social/src/discord.rs:6`.
  - Tray and close-to-tray: Electron's `main.js:433` close handler; the Rust `main.rs` has none.
  - Overlay contents: `assets/overlay.html:146-263` versus `gc-overlay/src/lib.rs:113`.
  - Auto-lock: `main.js:1201,1331`, with no equivalent in Rust.
  - Chat times are UTC in both apps (`Chat.js:308` `shortTime`), so not a gap.

| Feature | Electron | Rust | Matters to a player? |
|---|---|---|---|
| Group voice (join, mute, deafen) ✓ | `ActiveVoicePanel.js`, Chat, Groups and GroupPage | Missing | **High**: core to flying together |
| Push-to-talk global hotkey and voice settings | `VoiceSettingsPanel.js`, `functions/voicePttGlobal.js` | Missing | **High**, with voice. Note: Electron's default push-to-talk polling is one of the lag causes, so a port should use a real global hotkey |
| In-game overlay contents ✓ | Group roster (online, ship, location), voice strip, mini map | Different: the player's own kills, deaths, missions and counts | **High**: "where is my crew" is the overlay's job in Electron |
| System tray and hide-to-tray on close ✓ | `main.js:324-361, 433` | Missing: closing quits (history catches up at the next launch) | **Medium**: overlay, presence and chat stop when the window is closed |
| Identity auto-lock after idle (30 min default) ✓ | `main.js:1175-1201, 1331` | Missing | **Medium** (security on shared PCs) |
| Desktop notifications: click to focus, per-type toggles (group chat, broadcasts) | `main.js:1643-1680`, `Settings.js:1287+` | Partial: one toggle, title and body only, nothing on Linux | **Medium**: group pings are missed |
| `fabric://` links open the app (website sign-in, share links) | `main.js:667, 86, 899` | Different: the player pastes the link | **Medium** |
| Chat attachments, slash commands, people list, create channel | `Chat.js:23, 381, 398` | Missing (noted in `chat.rs:10`) | Medium |
| Group detail: Fleets tab, Composition, Fabric inspector | `Groups.js:182-191`, `GroupComposition.js`, `GroupFabricInspector.js` | Missing | Medium (Fleets and Composition); low (inspector) |
| Member markers on the map, 3D explorer | `UniverseExplorer.js`, map pages | Missing (known) | Medium (markers); low (3D) |
| Contracts with more than one authority | `MissionPage.js` | Cannot complete in either app (DECISIONS item 12) | Medium for contract users |
| Discord bot setup (app id, token, announce kills and joins), identity link, role browser | `Settings.js:1002-1044`, `DiscordChatSettings.js` | Missing; only channel direction and announce channel | Medium for org leads, low for others |
| Adding a device by QR code | `QrScanOverlay.js` | Missing (says so on screen) | Low–medium; **passport sync replaces this area** |
| Pubkey emoji fingerprint at sign-in | `PubkeyEmoji.js` | Missing | Low–medium (spotting a fake sign-in) |
| Start at login on macOS and Linux | `main.js:298-321` | Windows only | Low |
| LAN access toggle for the web dashboard | `Settings.js:791` | Server supports it; no switch in the app | Low |
| Fabric Messages "View tree" | `FabricMessages.js:190` | List, pause and clear only | Low |
| Deep links `#fleet?id=`, own-profile settings, My notes, "Open in Chat" prefill | `Fleet.js`, `ProfilePage.js`, `IdentityNotePanel.js` | Missing (known, DECISIONS Wave 2d) | Low |
| Offline notice inside pages | `OfflineNotice.js` | Different: tabs are hidden in Offline Mode | Low |
| Restart-relay button | `Settings.js:759` | Missing; gc-bridge restarts the sidecar by itself | Low |
| Ledger place names from the wiki | `functions/*` | Missing (known) | Low |
| Auto-update | none | Rust only (opt-in, signed) | Rust is ahead |
| Onboarding, seed backup, unlock, bell, broadcasts, dock, map, fleets, files, wallet, snapshots | various | Present | — |

**Where the separate `feature/passport` sync will land** (not reviewed here; listed from `rust/docs/upstream/feature-passport.md`):

- Sign-in: `FabricLoginModal` is replaced by `PassportSignIn`. Affects `gc-screens-identity/src/identity.rs:871` and the `fabric://` row above.
- Linked devices: `LinkedDevices` becomes `LinkedSigners`. Affects `identity.rs:779-841` and `settings.rs`. The cross-sign call at `identity.rs:817` goes away upstream.
- Onboarding, seed wizard and key file: new derive and vault shapes.
- Group wallet: withdrawal routes called from `gc-screens-social/src/group_detail.rs` are removed upstream.
- Smaller upstream changes:
  - `Settings.js` shrinks, which may change the Discord, LAN and voice rows.
  - `GroupFabricInspector`, `Notifications`, `MissionBroadcastBanner`, `PubkeyEmoji`, `QrScanOverlay` and `WalletConstruct` change.

## Open decisions: options and recommendations

Decision 1 (sync to `feature/passport`) is decided yes and is not covered here.

### Decision 2: Baseline measurement on Neo's slow PC

What exists:

- `rust/tools/measure-electron.ps1` and `measure-rust.ps1`. Both are read-only and run by Neo.
- Every speed number so far comes from a GitHub Windows test machine with a synthetic archive.
- The reason for the rebuild (the PC lags) has not been measured on the PC that lags.

| Option | Trade-off |
|---|---|
| A. Neo runs both scripts as designed (Electron first, then Rust from the CI-built MSI, or Microsoft Installer package) | About an hour of his time. The only way to know the rebuild fixes *his* problem. The MSI is unsigned, so Windows SmartScreen will warn once |
| B. Skip; trust the CI numbers | Free. But the CI machine is not his PC, and the synthetic log is not his log |
| C. Run only the Rust script, with Electron's numbers taken from his own impressions | Half the effort. No before/after comparison |

**Recommendation: A, before the "instead of Electron" decision (6).** Finding 1 (one missed health check hides tabs) is exactly the kind of thing a slow PC would show, so watching the Rust run there is worth it too.

### Decision 3: Look and feel

There are four sub-questions. Today's state:

- **Overlay opacity.** The Rust overlay default is 1.0, with a slider from 0.2 to 1.0 (`gc-app/src/settings.rs:87`). The background colour alone is about 45 % opaque; Electron's is about 22 %.
- **Status colours.** Teal for friendly, orange-red for crimestat.
- **Contract signing.** Done through a narrow sidecar route (DECISIONS item 12).
- **Tab count.** 13 tabs plus Network when signed in and in Advanced mode, as screenshot 02b shows.

| Sub-question | Options | Trade-off |
|---|---|---|
| Overlay opacity | (a) keep 45 %; (b) default to Electron's 22 % look and keep the slider; (c) default lower still | (b) looks familiar to current players and the slider covers taste. Lower opacity is harder to read on bright scenes |
| Status colours | (a) accept the kit's teal and orange-red; (b) copy Electron's exact colours | (a) reads well on the dark theme. (b) is one table change if Neo prefers the old look |
| Contract signing shape | (a) keep the narrow route (the sidecar builds the message itself and refuses anything else); (b) a general "sign this" action | (a) is safer: the window can never be tricked into signing arbitrary text. (b) is more flexible but is a signing oracle |
| Too many tabs | (a) leave flat; (b) group into about 5: Play (Home, Deaths, Ledger, Mining, Shards), Social (Contracts, Groups, Chat, Fleets), Map, Wallet, Network; (c) let the player hide tabs | (b) is a shell change of about 1–2 days (M). (c) adds settings to maintain |

**Recommendation:**

- Opacity: (b).
- Colours: (a), unless Neo dislikes them on the screenshots.
- Signing: (a), the narrow route.
- Tabs: (b), after Neo looks at screenshot 02b.

### Decision 4: Fabric package pins

`package.json` pins `@fabric/core`, `http`, `hub` and `discord` to the **branch** `#feature/rsi`. The lock file pins exact commits. If a branch is rewritten or deleted upstream, those commits can become unfetchable, and the build (and the MSI) breaks. `bundle.py` already fails loudly when that happens. The house rule forbids forking or copying Fabric.

| Option | Trade-off |
|---|---|
| A. Neo asks Eric to put a tag on each pinned commit (or to publish versions) | Free and quick for Eric. Tags keep commits fetchable. Depends on Eric agreeing |
| B. Add a weekly CI job that only checks the pinned commits can still be fetched | Early warning, no copying. Does not prevent the loss |
| C. Keep the fetched packages in a CI cache or artifact outside the repo | Survives a lost commit for a while. Arguably a copy, so it needs Neo's ok under the "never fork or copy" rule; caches also expire |
| D. Move the pins to Fabric `master` once Eric merges `feature/rsi` | The cleanest long-term answer. Not available yet: core is 139 commits ahead on the branch |

**Recommendation: A plus B now, then D when upstream merges.** Avoid C unless Neo explicitly agrees.

### Decision 5: Release signing key and where releases go

The updater only installs an MSI signed with the Ed25519 key built into the app. Today that key is a placeholder, so every update is refused (`gc-update`, DECISIONS item 15). This key is separate from Windows code signing (Authenticode), which is what removes the SmartScreen warning.

| Who holds the key | Trade-off |
|---|---|
| A. Neo's own PC, plus a backup on an offline USB drive; he runs `sign-release sign` for each release | The safest arrangement. A manual step per release. Losing both copies means shipping a new app version with a new key by hand |
| B. A GitHub Actions secret on the fork | Convenient. Anyone who can change workflows on the fork (today only Neo, but also any token or agent with that right) can sign an update that every install will trust |
| C. A secret in a protected GitHub "environment" that needs Neo's approval for each run | Middle ground: automated, but Neo clicks approve. Still lives on GitHub |

| Where releases go | Trade-off |
|---|---|
| A. The fork's GitHub Releases (the updater's default feed) | Free, already wired, and the updater's host checks match it |
| B. No public releases; Neo hands the MSI to testers directly | Most private. The updater has nothing to fetch |

**Recommendation:** key option A (offline on Neo's machine, with a USB backup), and releases on the fork's GitHub Releases only when Neo says. Keep the updater's default of off. Consider Authenticode code signing later; it costs money and needs his yes.

### Decision 6: Beside Electron or instead of it, and inbound Fabric connections

What the code does:

- **Separate data.** The Rust app keeps its own data folder (`GoonCitizen-rs`) and its own SQLite history (SQLite is the file-based database), and only reads the game logs.
- **The two apps' Fabric peers both want port 7777.** Both Electron and the sidecar default the Fabric peer to listening on TCP port 7777 (`services/LiveRelay.js:252-262`; gc-bridge sets no port by default, `gc-bridge/src/config.rs:72`). The listen address falls back to all network interfaces (`LiveRelay.js:39-49`; the real Fabric helper was not read). Run side by side, one of them is likely to fail to listen on 7777 (inferred, not run).
- **Same identity online twice.** If the same identity is imported into both apps, it will be online twice.
- **The web dashboard port is not a clash.** gc-server falls back from 3041 to 3042, so that part is handled.

| Option | Trade-off |
|---|---|
| A. Beside Electron, Rust Fabric off (`SC_FABRIC=0`, or a setting) | No port or identity clash. Rust gives the fast history, overlay and screens; Electron keeps voice, tray and the group overlay. Two apps open |
| B. Beside Electron, both with Fabric on (give the sidecar a different port) | Both work, but the same identity is online twice, presence and notifications are doubled, and it is confusing |
| C. Instead of Electron now | One app and the full speed benefit. Players lose voice, push-to-talk, tray, the group overlay and auto-lock (parity table) |
| D. Instead of Electron once those gaps are closed and the slow-PC baseline (decision 2) is good | The right end state. Voice and tray are about a week or more of work (L) |

| Inbound Fabric connections | Trade-off |
|---|---|
| A. Dial out only (do not listen) by default | No Windows Firewall prompt for `node.exe`, nothing exposed on home networks. The PC cannot be a relay for others, so peers find it only through seeds |
| B. Listen, as Electron does | Better connectivity. A firewall prompt, and an open port on every player's PC |
| C. Dial out by default, with a Settings switch to listen | A sensible middle; a small UI and gc-bridge change (S) |

**Recommendation:**

- Beside or instead: A now (beside, Rust Fabric off), moving to D.
- Inbound connections: C (dial out by default, opt-in listening).

## Checked and fine

- No blocking work on the drawing thread:
  - File reads for uploads, fleet imports, library thumbnails and map tiles run on helper threads (`files_tab.rs:355-363`, `fleet.rs:1310-1321`, `library.rs`, `places/assets.rs`).
  - Key encryption runs on a helper thread (`identity/common.rs` `Task`).
  - Sidecar calls go through `Remote` worker threads.
  - Native file pickers run on a helper thread.
- The idle shell does not keep redrawing (existing test `idle_shell_does_not_repaint_continuously`). Game-log screens refresh on history events, rate-limited (`gc-screens-local/src/bg.rs`).
- Toasts schedule their own expiry redraw.
- The overlay redraws only when its content changes and it is visible (`overlay_view.rs:47-52`, tested).
- No `unwrap` or `panic` in non-test screen code, apart from fixed regular expressions. The string slicing I checked is guarded by length or character-boundary checks.
- Links open only for plain `https://` addresses (`shell.rs:1560`).
- The key is wiped from memory after unlock (`Zeroizing`).
- After a sidecar restart, the sidecar is unlocked again with the kept key (`gc-bridge/src/sidecar.rs:458`).
- The update installs only on the player's click (tested).
- Detail pages show exactly one Back button (tested). Unknown routes give a toast instead of a blank page.
- Corpus import and remove failures show an error toast (`runtime.rs:744-751`).
- The accessibility bridge (AccessKit) is enabled. Buttons, stat tiles, badges and table headers have names.
- Chat times are shown in UTC, the same as Electron (`Chat.js:308`), so they are not a regression.

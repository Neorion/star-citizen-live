# GoonCitizen-rs (Rust + egui) screenshots

Taken 2026-12-02 on branch wave3/screens (commit 4b675fd), release build, 1280x820 window under a virtual X display (Xvfb).
Retaken the same day on branch wave3/ui-polish (commit 3267b5f) after the UI fixes: 02, 02b, 06, 09, 10, 10b, 14, 17b, 20, 25, and the new 26. The rest are still from 4b675fd.
Retaken headless on 2026-12-04 (branch opt1/ui) after the egui 0.38 update: 15c, 15d, 15e and 15f (device box text about one pixel to the left). The rest still match.
Data: a synthetic log archive from `gc-perf gen` (placeholder pilots `TestPilot`, `TestPilotTwo`, `Outlaw-Joe`; random ids; documentation-range IP), plus ~30 event lines appended to Game.log during the run to show live updates. The identity is a throwaway demo key made for these shots. Fabric sidecar ran locally with its peer network switched off (`SC_FABRIC=0`), so no peers connected.

| File | What it shows |
|---|---|
| 01-onboarding-no-sidecar.png | First-run "Welcome, Citizen" with the Fabric sidecar off (create identity disabled) |
| 01b-onboarding-fabric-on.png | Same screen with the sidecar running |
| 02-home-missions.png | Home > Missions: stat tiles, outcome donut (ended missions), by type and by faction (every mission started; open ones drawn as a hollow tail and explained under the bars) (no identity) |
| 02b-home-signed-in.png | Home after unlocking an identity: full tab strip incl. Contracts, Files, Groups, Chat, Wallet; Global chat button in its own strip at the bottom |
| 03-home-quantum.png | Home > Quantum: QT tiles and destination table |
| 04-home-pilots.png | Home > Pilots: per-pilot table and comparison cards |
| 05-home-deaths-kills.png | Home > Deaths & kills tables |
| 06-home-when-you-fly.png | Home > When you fly heatmap (legend: brighter = busier) |
| 07-deaths.png | Deaths tab: classified death list with filters and Rescan |
| 08-ledger.png | Ledger tab, empty state (synthetic logs have no shop lines) |
| 09-mining.png | Mining calculator with a sample rock (9,200 kg, 25 % resistance); result tiles wrap to the window width |
| 10-network-live-feed.png | Network > Feed (live feed) with appended live events: friendly names, no instance ids (Raw lines shows the original line) |
| 10b-network-feed-combat.png | Live feed filtered to Combat |
| 11-settings-general.png | Settings > General |
| 12-settings-game-log.png | Settings > Game log (log path and imported archive) |
| 13-settings-overlay.png | Settings > Overlay |
| 14-overlay.png | The in-game overlay window (300x420) with live kills, a death (the player killed by Outlaw-Joe) and missions; long names cut with an ellipsis |
| 14b-overlay-group.png | The overlay's "Primary group" view (300x420): group name, online count, voice line, members online first with ship and location; a long handle cut with an ellipsis. Rendered headless on 2026-12-03 (branch feat/overlay) by `cargo test -p gc-overlay --features snapshots` with placeholder data, over a dark stand-in for the game; not a real window |
| 14c-overlay-no-group.png | The same view with no primary group picked: the hint to pick one in the Groups tab (same headless render) |
| 14d-overlay-both.png | The "Both" view: counters, then the group; the kill, death and mission lists follow below the members (same headless render) |
| 15a-voice-panel-talking.png | Active voice panel (port of Electron `ActiveVoicePanel`) in push-to-talk: room and count, "Talking", speaking dots, a volume per member, a member still connecting, and the group, mute, hold-to-talk (held, green), deafen and leave buttons. Rendered headless on 2026-12-03 (branch voice/ptt-ui) by `cargo test -p gc-screens-voice --features snapshots` with placeholder data; widget only, not a real window |
| 15b-voice-panel-vad-muted.png | The same panel in voice-activity mode, muted and deafened (accent buttons), an error above it and a member with no link (same headless render) |
| 15c-voice-settings-ptt.png | Voice settings (port of `VoiceSettingsPanel`, plus device pickers and a level meter): push-to-talk on, bind Shift+Tab with Rebind and Reset, input level, microphone and speaker pickers (same headless render) |
| 15d-voice-settings-capture.png | Settings while capturing a new bind: "Press a key…" with the accent ring, Cancel, Reset disabled; Escape cancels (same headless render) |
| 15e-voice-settings-vad.png | Settings in voice-activity mode: sensitivity slider (0.04 to 0.4, step 0.02, as Electron) and the live meter with the threshold mark; green while above it (same headless render) |
| 15f-voice-settings-not-joined.png | Settings before joining: a Ctrl+V bind, the note shown when global push-to-talk cannot start, the "Test microphone" toggle (re-rendered 2026-12-03 when it was added), and the meter idle until the test or a call starts (same headless render) |
| 15g-voice-join-button.png | The group's Join or Leave voice button: not in voice, in this group's room (green), joining (disabled), and a join error beside it (same headless render) |
| 15-identity-menu.png | Header identity menu before setup |
| 16-map.png | Map tab, universe view (needs the sidecar) |
| 17-fleets.png | Fleets tab with a custom fleet (no identity) |
| 17b-fleets-signed-in.png | Fleets after sign-in with a new custom fleet (presence strip, Global chat button) |
| 18-identity-seed-backup-redacted.png | Seed-phrase backup step; words and key hidden by hand in the image |
| 19-contracts.png | Contracts board, empty |
| 20-groups.png | Groups after creating the private group "Demo Wing"; it opens normally |
| 21-chat.png | Global chat with three local messages |
| 22-network-peers.png | Network > Peers (Fabric idle, default seed peers listed) |
| 23-settings-identity.png | Settings > Identity & presence |
| 24-identity-locked-unlock.png | Locked identity: unlock prompt at launch |
| 25-wallet.png | Wallet (regtest, hub offline): plain explanation, Retry and the raw detail; escrow and group wallet panels |
| 26-files.png | Files tab (Advanced mode on, sidecar running, Document Exchange on with `SC_DOCUMENTS=1`) |
| 27-stability-health.png | Stability tab, Session health: sessions, verified and inferred crashes, disconnects; one row per game build with the average session length (inferred) and disconnects by cause category; recent crashes (cause 30013) with time to crash and signal; the verified or inferred note for each number. Rendered headless on 2026-12-03 (branch round5/stability) by `cargo test -p gc-screens-local --features snapshots --test stability_snapshots` with placeholder logs; tab content only, not a real window |
| 27c-stability-server.png | Stability tab, Server health: latest minute, last hour of server frame rate as bars, one row per server (same headless render, 2026-12-23, placeholder data) |
| 28-cockpit-hologram.png | Cockpit tab in a ship, Hologram look, default window size. Drawn headless on 2026-12-27 by `cargo test -p gc-app --features pictures --lib -- --ignored cockpit_pictures` with made-up values; tab content only, not a real window |
| 28b-cockpit-clean.png | The same in the Clean look (the default) |
| 27b-stability-ships.png | Stability tab, Ship usage: hours per ship (hour-bucket presence, inferred), sessions and last flown (same headless render) |

Not captured: Discord, detail pages.

Files shows only with Advanced mode on, Offline Mode off, the sidecar running and Document Exchange on (`SC_DOCUMENTS=1`, or `documents.enable` in `settings/local.js`, then restart). Settings > General names the missing condition.

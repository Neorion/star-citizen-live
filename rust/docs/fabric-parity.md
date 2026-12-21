# Fabric features: original app and Rust build

Reviewed 2026-12-21 at `546620d` by reading the code (nothing was run against
real peers). The original app is the upstream tree in `rust/UPSTREAM.md`.
Most missing features still run in the sidecar and only lack a Rust screen.
"Checked" means a second look at the code confirmed it; the rest come from
one reading and need a check before work starts.

## Fixed after the review (2026-12-21, Neo: "Start the fixes")

1. Offline Mode only hid tabs. It now sets the sidecar's own Offline Mode
   (peer network, Discord, voice, sharing) and leaves a voice call.
2. Feed's Peers and Groups filters had nothing to show. The feed now asks
   the sidecar while more than "Local" is chosen.
3. History shared with groups and peers began with each launch. The app now
   writes its stored history for the sidecar before starting it. On the very
   first run, logs still being imported are shared only after a restart.
4. Discord bot setup (token, webhook, App ID, what to post) is on the Discord
   page. The false "LAN access is under Relay" text is gone.
5. Wallet history amounts: the Hub's `ourAmount` is BTC, not sats.
6. Starting mid-game: the sidecar gets the session's newest login, ship and
   place lines.

## Missing or partial

| Area | Not in the Rust build | Checked |
|---|---|---|
| Chat | Starting a direct message; people list and member cards; channel search; slash command menu | no |
| Chat | File attachments | yes |
| Groups | Subgroups; page address, colour, RSI tag, pinned and bridged channels; activity log | yes |
| Groups | Group fleets; members' online state, ship and map; pinning groups; Fabric inspector | no |
| People | Private notes (write, pin, share) | yes |
| People | A peer's profile from Peers | no |
| Presence | Ship, place and destination set by hand; which groups see you | yes |
| Identity | Switching account or network | yes |
| Identity | Importing `FabricAccountVault` files (PICKUP); pairing with the Passport extension on the same PC (likely) | no |
| Wallet | On by default (`SC_BITCOIN=1` is needed) | yes |
| Wallet | Transaction builder; test-coin faucet | no |
| Discord | Identity link; member and server browser; permission warnings and invite link | no |
| Notifications | Pop-ups for group chat, invites, decisions and wallet; a switch per type; opening the item on click | partly |
| Links | `fabric:` links opening the app | yes |
| Reach | Dashboard on phones or the LAN | yes |
| Reach | Android; hosted server | no |
| Network | Hub list | yes |
| Network | Message bodies, type chips and true pause state | no |
| Smaller | 3D universe view; Top pilots table; creator, dates and applicants' messages on a contract; per-app sync rows | no |

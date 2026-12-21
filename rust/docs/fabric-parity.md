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

## Built in the parity round (2026-12-21, Neo: "Go as far as you can without me")

No JavaScript was changed. "Checked" routes answered as expected from the real
sidecar with the peer network off and throwaway identities. Nothing was tried
between two real peers, with Discord or with a wallet. The main new screens were
looked at as pictures drawn from test data, not in the running app.

| Area | Now in the Rust app |
|---|---|
| Chat | Direct messages; people list and member cards; channel and people search; attaching and saving files; `/` commands; pinned list |
| Groups | Private groups load (they answered 403 before); member state, ship and place; settings (address, colour, RSI tag, pinned and Discord channels, visibility); subgroups; activity log; shared fleets (read only); pins; inspector (advanced mode) |
| People | Profile from Peers; groups in common; private notes (write, pin, share) |
| Presence | Status text, ship, place and destination by hand; which groups see you |
| Identity | Switching account number or network, always with the password |
| Network | Hub list; message types, details and the sidecar's real pause state |
| Discord | Account link by code; servers and members; missing bot permissions; invite link |
| Notifications | Pop-ups for invites, decisions, signing, wallet, public, group and direct chat, also with the window hidden; a switch per kind; a click opens the item |
| Links | `fabric:` links open the app (Windows, off by default); a link only fills in a form |
| Contracts | Who opened it, when, and applicants' messages |

The Top pilots table was never missing: it is Home's Pilots view.

## Still missing, and why

| What | Why |
|---|---|
| Real file transfer in chat | The sidecar sends only the file's listing; its purchase route answers 501. Only files already on this PC can be saved |
| Deleting notes; editing saved notes | No delete route; the sidecar refuses your own edit (short and long key forms compared in `_updateIdentityNote`) |
| Moving a subgroup; join-request text and journal of a private group | The sidecar ignores `parentId` on change, and treats this app as a visitor on `/groups/:id` routes. A real fix lets the sidecar treat the launch token as the unlocked identity |
| `FabricAccountVault` import; Passport extension pairing | Needs a new sidecar route. The recovery phrase works |
| Wallet on by default; sending funds; test-coin faucet | Neo's decision: money |
| Dashboard on phones or the LAN; Android; hosted server | Neo's decision: opens the app to other devices, or a separate product |
| 3D universe view; group map; Discord message tree; per-app sync rows; voice from a member card | Small, not started |

## Privacy facts found on the way (from the sidecar's code)

- Direct messages, shared notes, presence and group chat (unless sealing is on)
  are signed but readable by the peers that pass them on. The screens say so.
- A private group's name and address go to connected peers.
- A channel pinned from Discord copies group chat into that channel.
- Accepting a join request makes that person a signer of the group.

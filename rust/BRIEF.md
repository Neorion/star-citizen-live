# GoonCitizen (Rust edition): a plain-English brief

*Last updated 2026-12-23. Written for Neo and for anyone joining the project.
For agents and developers, the detailed guides are [`PICKUP.md`](PICKUP.md)
and [`../HANDOFF.md`](../HANDOFF.md).*

Labels used here: **verified** means a test or a real run showed it.
**Inferred** means it was read from code or estimated, not run.

## What it is

GoonCitizen is a free companion app for Star Citizen that runs beside the
game on a Windows PC. It reads the game's own log file (`Game.log`) and
never changes the game. From that log it builds a picture of your sessions:
your deaths, what you bought and sold, your cargo runs, travel times, the
mining you did and how stable the servers were.

This branch (`rust-rebuild`) is a rebuild of the original Electron app in
the Rust programming language. It aims to be faster, lighter and easier to
install. Group features (chat, groups, wallet, voice) still run through a
small helper program, the "sidecar", which runs the original JavaScript
code. The Rust app never rewrites that code.

## What you can do with it today

| Tab | What it shows | Needs the helper? |
|---|---|---|
| Home | Session summary, and a "Where you are" line read from your log (marked *inferred*) | No |
| Contracts | Contracts players post for each other, with bitcoin rewards. In-game contracts are hidden unless you tick "From log" | Yes |
| Map | A clickable galaxy → system → planet map, a place search and recent location reports | Yes |
| Deaths | Your deaths and ship losses, and what caused them | No |
| Ledger | Money spent and earned at kiosks and terminals, rebuilt from the log (*inferred*) | No |
| Cockpit | Your ship, shields, fuel, vitals and alerts, live from the game (needs Game telemetry on). Below it, where you left each ship, which also works from the log (*inferred*) | No |
| Stability | Server crashes, disconnects and how long sessions lasted. Server health shows the server's frame rate and ping minute by minute (needs Game telemetry and its Debug Info option) | No |
| Mining | A calculator: pick your ship, lasers, modules and gadget, type a rock's scan values, and see whether it will crack | No |
| Cargo | Your hauling contracts as a pickup → drop-off board, with travel times between stops and a "suggest order" button. Marks the stop you are at when Game telemetry is on. Drop-offs the log does not name use the contract title's destination (*inferred*) | No |
| Game contracts | Every contract of this game session from your log, active and done, with each objective's progress, plus Resync, Clear carried over and Clear finished | No |
| Quiet servers | Estimated quiet times by region, in your own time zone | No |
| Network, Groups, Chat, Wallet, Library, Files | Group and sharing features | Yes, plus an unlocked identity for some |

There is also a small overlay on top of the game (with your tracked contract when Game telemetry is on), a system-tray icon and
group voice with push-to-talk. Pop-ups tell you about invites, decisions and messages,
also when the window is hidden; Settings has a switch for each kind.

## How good is it?

- **Speed** (verified on GitHub's Windows machines with a 4 GiB log archive):
  the live feed is ready in about 0.4 to 0.8 seconds. The app uses about
  60 MB of memory and almost no processor time when idle.
- **Accuracy** (verified): on the shared sample logs, the Rust app rebuilds
  exactly the same history as the original Electron app.
- **Tests**: over 900 automated tests run on every change (verified), on
  Windows and Linux.
- **Installer**: a Windows installer (MSI) is built for every change and
  passes install, upgrade and uninstall checks (verified). It is not
  published anywhere yet.

## Star Citizen 5.0 (went live 18 December 2026)

Round **U1** checked the app against your first 5.0 logs (verified on game
builds 13468618 and 13119881):

- **Still works:** quantum travel, location, logins, your ship spawning,
  leaving the pilot seat, and the death marker.
- **Fixed:** ship destroyed. The game changed this line in 4.10, so the
  app now reads the new line (verified on 4.10 and, on 23 December, 5.0).
- **Added:** the five new 5.0 ships, and a "Where you are" line on Home and
  Map.
- **Corrected:** the Nyx I place names added on 18 December were wrong. The
  game moves those names around, so the app now describes the place instead
  ("Nyx I swamp sector").
- **Cargo and contracts on 5.0:** the lines from your first hauls are read
  (verified on 18 of your logs, 23 December).

Rounds **U2** and **U3** use CIG's official telemetry feed, on this PC only:
the Cockpit tab, alerts, where you left your ships, server health, "You are
here" in Cargo and your tracked contract on the overlay. All of it is built
and tested against CIG's own test server; none has met the real game yet.

## What waits on you (Neo)

1. **Turn on Game telemetry**: in Settings > Game telemetry, paste the
   passphrase from the game's options (Comms, FOIP, VR & Head Tracking), then
   fly a ship, land and stand up. That is the first real test of the feed.
2. **Take one 5.0 contract screenshot** with Medal for the screenshot reader.
3. **In game:** check the Galaxy, Liberator, MPUV cargo module and cargo
   pod layouts.
4. **A support and privacy contact** for the telemetry feature. CIG's terms
   ask for one before any release that includes it.
5. **Publishing:** whether, where and how to publish the app (GitHub
   Releases or not, and who holds the signing key). Nothing is published
   until you decide.
6. **Older open decisions:** the look and feel, beside Electron or instead
   of it, and the private data in old public branches. They are listed in
   [`PICKUP.md`](PICKUP.md) under "Open decisions".

## Proposed next: a better Map (ideas, not started)

Your feedback on 2026-12-19 was that the map "experience is very lacking".
The ideas below come from your Verseview (VERSEMAP) project. Verseview only
ever built a galaxy-level map, so it lends **ways of showing things**, not
map data.

1. **Click a place → side panel** showing what is there: your ships, your
   last visit, your trips, your deaths and prices. Small.
2. **Press `/` to search anywhere:** places, ships and contracts in one box.
   Small.
3. **"You are here" on the map itself,** with the age of the reading
   ("seen 12 min ago in your log") instead of false precision. Small.
4. **Layer switches:** your cargo route, deaths, ship-loss spots, quiet
   servers, and later live telemetry. Small to medium.
5. **Activity ripples:** a short pulse where a log event happened (arrival,
   death, contract). Small.
6. **Your own pins and notes** that fade over time, such as a wreck, a
   hostile or a mining spot. Small.
7. **"Locked" systems** with no data yet shown greyed out (Nyx today).
   Small.
8. **A system view** with a star, orbit rings and moons, drawn as a diagram
   rather than to scale. Large; it needs a source for the planet and moon
   hierarchy (the Star Citizen Wiki API is free and needs no key).
9. **Verseview's look:** near-black background, cyan for you and friends,
   amber for travel and stale data, red only for hostile, plus a status bar
   showing how fresh each source is.

One more fix: the Map tab is hidden whenever the helper is off, even though
the log-based parts don't need it. A better Map would show the log-based
layers without the helper.

## Where things live

- **Code:** `rust/` on the `rust-rebuild` branch of `Neorion/star-citizen-live`.
- **Detailed state:** [`PICKUP.md`](PICKUP.md) (the agents' guide),
  [`DECISIONS.md`](DECISIONS.md) (why things are the way they are),
  [`README.md`](README.md) (technical overview).
- **Picking up on another machine or session:** [`../HANDOFF.md`](../HANDOFF.md).

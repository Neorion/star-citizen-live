# Game telemetry in GoonCitizen-rs

What the release page shows before download, as CIG's Star Citizen Developer
Terms ask (section 4: explain what the tool does, its limits and how it uses
data, and give a support and privacy contact). The app shows the same words
under Settings > Game telemetry; `gc-telemetry`'s tests check the two match.

## What it does

Reads the telemetry stream Star Citizen 5.0 offers to programs on this PC, using CIG's official SDK. The Cockpit tab shows where you are, your ship's shields, hull, fuel, flight numbers, warning lights, power and weapons, quantum travel and, on foot, your vitals, and where you left your ships. Alerts (incoming missile, low fuel, pull up and more) show at the top of the window and play a short sound; each one can be turned off. Your tracked contract shows on the overlay, the Cargo tab marks the stop you are at and, if the game's Debug Info option is on, the Stability tab shows server frame rate and ping. If you turn them on, buttons in the Cockpit do one thing in the game per press, such as landing gear or lights: through the game's own action service or, if you allow it, by pressing your key for it.

## What it never does

It never acts in the game by itself: only your press on an action button does, once per press, and those buttons are off until you turn them on. Alerts only show and sound. It never changes the game's files. It never connects to another computer: only 127.0.0.1 on this PC. It never reads other players' data.

## How it uses your data

What it reads is shown to you only, on this PC. Live numbers stay in memory and are dropped when the game stops or you turn this off. Two things are saved, in the app's data folder on this PC: where you last left each ship (name, place, time, server), and one line a minute of server health, kept 30 days. Nothing is sent to a server, shared with your group or Fabric, or used to track you. Desktop notifications for alerts stay off unless you turn them on. Your player handle and aUEC balance are ignored.

## Your passphrase

Kept in your system keychain (Windows Credential Manager on Windows), never in a file or log. Forget removes it.

## Limits

Off by default. Works only while the game runs with Game Telemetry turned on in Options > Comms, FOIP, VR & Head Tracking. Turn on Game Telemetry Actions only if you want the action buttons. Leave Local Services Access on Local Only. CIG may change or end the stream with any game update.

## Support and privacy contact

Not named yet. It must be named here and in the app before any release
that includes the telemetry reader.

## Independence

GoonCitizen is an independent, free fan project. It is not endorsed by, sponsored by or affiliated with Roberts Space Industries or Cloud Imperium Games.

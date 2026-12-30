# Cockpit: matching Spooner Systems (proposal, 2026-12-27)

**Status, 2026-12-29:** package 5 (action buttons) is built. **Package 1 is
built in part**: the 3D figure, what is worn and carried, and the vitals and
surroundings tiles. Still open in it: faults 1 to 3 and the heartbeat line. The rest is a
proposal. Neo said of the new
Cockpit: "still very basic, no FPS armor model".

Checked by reading Spooner 0.2.5's readme, licence, files and live On Foot
screen, and our Cockpit with live game data. Its other tabs come from its
readme only. None of its code, design or models may be used (its licence).

## Where its look comes from

| What | Finding |
|---|---|
| Ships | 177 model files, about 1.1 GB. Its licence says they are taken from the game's files. The Gladius alone has about 910,000 triangles |
| Armour | A body model plus 495 armour and clothing parts and 66 weapons, 82 MB with the body. Its file list points to the game's own model paths, so also game files (inferred) |
| Which armour you wear | Not in the game's telemetry (verified: no such field). `Game.log` names each piece and its slot (verified on real logs). Spooner showing it from the log is inferred |
| Drawing | A real 3D engine (three.js) with a glow effect |

**Our app already reads those log lines** (`inventory:attachment` in
`gc-parse`) and shows them nowhere. The information is there; the model and a
3D view are missing. Of 25 different pieces and slots in 40 recent logs, 15 say
light, medium or heavy; the rest are undersuits, one undersuit helmet and
"Default" (probably an empty slot, inferred).

## Faults seen in our live Cockpit

1. Weapon names show as raw codes (`ESPR_LaserCannon_S4_<number>`). The game is
   meant to send a readable name; we show whatever arrives.
2. Hydrogen showed 0 % with a "refuel" alert on a landed ship with its engines
   off. Real or not: unknown. The game may send 0 when it has no reading. Needs
   one check against the in-game gauge.
3. Several boxes are mostly empty; the alert pop-up covers the tabs.
4. Every spacecraft has the same drawing.

## Where the models could come from

| Source | Gets us | Allowed? |
|---|---|---|
| A. Our own models, made by our own code | A 3D armoured figure (light, medium, heavy per slot) and a ship shape per class. Not the exact item | Yes |
| B. The game maker's Fan Kit | Its page lists "3D Models". Which ones, unknown | Probably the best official route. The agreement needs Neo's sign-in; not read |
| C. FleetYards ship files, downloaded when needed | Real ships, no armour | Unclear. No terms found for the files, and the art is still the game maker's |
| D. Reading models from the player's own game files | Real ships and real armour, closest to Spooner | Not without written permission. A free tool for it exists (StarBreaker, MIT code), but that covers the tool, not the art |

Why D and C wait: the telemetry licence says "Any other asset or use needs RSI's
written permission" and lets RSI end access at once for unauthorised public
distribution of artwork. The game's EULA also bars copying its content. Other
fan tools doing it is not permission.

## Quality bar (Neo, 2026-12-29)

Neo sent Spooner's On Foot, Flight and Map screens: "this is the standard of
quality you need to aim for". We match the quality with our own design, and copy
no code, styling, artwork or models.

1. **New look and On Foot page:** built 2026-12-29, pushed 2026-12-30 at Neo's
   word after seeing pictures. It grows with the window.
2. **Flight page in the same look:** outlined, not approved.
3. **Map in the same look:** outlined, not approved.

Can't match for now: exact game models (needs permission), party health
(telemetry terms), aUEC balance (we don't read it).

## Packages

**1. On Foot and real 3D (built in part, 2026-12-29)**
- A 3D view in the app we can turn with the mouse, with the hologram glow.
- Our own armoured figure. Helmet, torso, arms, legs, backpack and undersuit
  each follow what the log says is worn, with the item's name beside it.
- Carried items: in hand, two long guns, sidearm, two utility slots, grenades.
- Health ring, heartbeat line, and hunger, thirst, temperature, pressure,
  gravity and radiation as tiles.
- Fix faults 1 to 3.
- Model files sit behind one "model slot", so approved models can replace ours
  later without redoing the screen.

**2. Ships and the rest of Flight**
- Our own 3D shapes for about eight ship classes (light fighter, heavy fighter,
  freighter, large ship and so on), chosen by the ship the game reports.
- Shields drawn on the ship by face, hull colour, landing gear.
- Game data we receive and do not show: gear, VTOL, coupled mode, G-safe, speed
  limiter, doors, lights, air density, boost in use.
- A Server page: frame rates, ping and packet loss as 10-minute lines.

**3. Make it yours**
- Move, resize and pop out panels; fill a second screen; switch between On Foot
  and Flight by itself.

**4. Real models**
- Only after B or written permission allows it.

**5. Actions the player starts** (approved and built 2026-12-27, see
[`cockpit-actions-plan.md`](cockpit-actions-plan.md); not yet tried in the game)

Neo, 2026-12-27: "I want to revert on the not pressing buttons. The app should
have the ability to do it if the user initiates it. This would extend to
project Friday in future as a copilot feature."

- **Two routes, both in** (Neo, 2026-12-27: "We dont need to avoid. Gameglass
  already does key presses from a control surface"). Proposed: each button uses
  the game's action service when the game offers that action, else a key press.
- **Route 1, the game's own action service.** The SDK
  we pin (`6142464`) has `ListTriggerableActions` and `TriggerGameAction`
  (verified in its docs and code). The game accepts only actions on its own
  list, the same action at most once per 200 ms, and blocks them in menus and
  cutscenes. Elgato's page says combat actions are not on the list (not checked
  against the game).
- **Allowed by the licence, section 4:** "Send only documented commands that
  the player deliberately initiates". A telemetry update must never cause an
  action, and automated gameplay, bots and "prohibited macros" are barred.
- **Route 2, key presses**, sent only while the game is the window in front.
  Reviews say GameGlass simulates keyboard input; its own site claims an
  official partnership (no statement from the game maker found, terms unknown).
  The game's terms ban "auto" and "macro" programs and do not mention a single
  key press. Our telemetry licence says "documented commands" only, so whether
  route 2 fits a tool that also reads telemetry is unclear. Neo knows and chose
  to include it.
- **Route 2 needs a keyboard binding per action.** Read the player's bindings,
  never write them. The bindings file lists only changes from the defaults
  (inferred), so the game's default keys are needed too. An action with no key
  shows as "no key set".
- **Proposed rules:** off by default, with its own switch; one deliberate
  press sends one action; no action from an alert, timer, telemetry, peer or
  web page; show what was sent. Only route 1 gets an answer from the game; a key
  press shows "sent", never "done".
- The player must also turn on "Game Telemetry Actions" in the game's options.
- **Friday later:** a spoken or typed request may count as the player's
  "accessible input" (inferred). Friday acting by itself does not. One request
  that sets off several actions is unclear: ask the game maker first.
- **Changed with it:** the source check now allows one file to use the service
  and one crate to press keys, asked only by the buttons. The "never presses"
  wording changed, except for alerts, where it is still true.

## Spooner features, and where we stand

| Feature | Us |
|---|---|
| On Foot, Flight, contracts, alerts | Have, plainer. Packages 1 and 2 |
| Map, routes | Have. Its map covers more services and markers |
| Move and pop-out panels, auto switch | Missing. Package 3 |
| Blueprints, mining, refinery | Not found in our app. Separate projects |
| Tablet or phone view | Missing. The telemetry terms may not cover it; check first |
| Buttons that act in the game | **Wanted** (Neo, 2026-12-27). Package 5 |
| Keybind editor | Leave out for now. Package 5 reads bindings but does not change them |
| Party sharing live ship data | Leave out. The telemetry terms, section 5, bar pooling it |
| Reading the screen for mining numbers | Unclear with the game maker. Our H5 screenshot reader is separate |

Ours and not in its readme: the ledger, cargo load planner, safety net, quiet
servers and Fabric.

## Risks to check in package 1

- `Game.log` reports items as they are attached. No matching "removed" line was
  found, so a dropped item could linger. Check in play; show "last seen".
- The off-screen picture tests cannot draw this kind of 3D, so it must also be
  looked at in the running app.
- Memory: the target is 150 MB. Measure before and after; the 3D view must
  stop drawing when hidden.

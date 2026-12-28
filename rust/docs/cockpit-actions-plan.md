# Cockpit action buttons: build plan

Spec: package 5 in [`cockpit-parity-plan.md`](cockpit-parity-plan.md).
Approved by Neo on 2026-12-27 ("Build the buttons"). **Built the same day.**
Tested against the game maker's mock server and with made-up keys. **Never
tried in the real game.**

**Goal:** buttons in the Cockpit that do one thing in the game per press.

**How:** each button uses the game's own action service when the game offers
that action. If not, and key presses are switched on, the app brings the game
to the front and presses the player's key.

## Pieces

| File | Job |
|---|---|
| `gc-telemetry/src/actions.rs` | The only code that calls the game's action service |
| `gc-gamekeys` (new crate) | Read the player's keyboard bindings; press one key combination. The only code that sends key presses |
| `gc-app/src/cockpit_actions.rs` | The buttons, the choice of route, the settings. The only caller of both |

## Rules, each with a test

- Both switches are off by default; old settings files still load.
- Off means refused in the reader too, not just hidden.
- One press, one call. While one is running, the buttons wait.
- Never falls back to a key after the service was tried: that could act twice.
- Nothing is queued. Not connected means refused now, never sent later.
- Keys go out only while the game's window is in front, checked right before.
- No guessed keys. The key is the one set in our settings, else the keyboard
  binding saved in the game's file. Otherwise the button says what is missing.
- The game's files are read, never written.
- Only `cockpit_actions.rs` may start an action (source check in
  `gc-telemetry/tests/boundaries.rs`).

## First set

Landing gear, lights, doors, door locks, power, engines, shields, flight ready,
VTOL, coupled, speed limiter, G-safe, NAV/SCM. No combat actions.

## Only a live check can tell

- Which of these the game's list really offers.
- Whether the service accepts an action while our window has the focus.
- The game window's class and title, and whether it takes our key presses.
- An open chat box would receive the key as text.

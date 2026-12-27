# Cockpit on one screen (2026-12-27)

Neo asked for it on 2026-12-27 ("Build it"), after liking the look of another
fan-made dashboard. That app's licence keeps its code and design for its
author, and its ship models come from the game's files. **None of its code,
artwork, models or styling is used here.** What we share is general: a fixed
grid, large numbers and one clear colour per meaning.

## Why

The old Cockpit was a list of boxes that scrolled. In flight you need to know
where to look without searching.

## What it does

- Every reading has a fixed place. At the default window size nothing scrolls;
  a narrow window stacks to two columns and scrolls.
- In a ship: ship, speed, altitude, G-force, heading, fuel and quantum, you,
  tracked contract, power, warning lights, weapons, and a bottom line with the
  alerts that hold now.
- On foot or as a passenger: you, the air around you, and the contract.
- "Where you left your ships" stays below.
- A missing reading says "not reported". Nothing is guessed.
- It only displays. No button presses a game key.

## The ship drawing

A generic shape drawn by our own code: a spacecraft, a ground vehicle or a
plain hull, picked by the vehicle kind the game reports. It is **not** the
player's ship, and the hover text says so. The ring shows each shield face; the
shape turns amber, then red, as the hull drops.

## Approaches

1. **One fixed grid, our own drawing (chosen).** No licence risk.
2. Restyle the scrolling list. Less work, but keeps the main problem.
3. Real ship models. Needs permission we do not have (`collab/OPEN.md`, 4).

## Looks

The layout works in all four looks and follows the one picked in Settings >
Appearance. It was designed for **Hologram**. The default stays Clean.

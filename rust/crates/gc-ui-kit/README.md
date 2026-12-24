# gc-ui-kit

Shared egui design system for the GoonCitizen native app and its in-game overlay, in the design
language of ArtCraft Native: near-black surfaces, 15 % white hairlines, 3 px corners, 34 px controls,
brand blue for primary actions only. egui 0.36.

- `theme`: tokens, status colours (hostile, friendly, neutral, crimestat, success, warning), `apply`
  and `apply_overlay` (translucent, compact).
- `widgets`: primary/secondary/ghost buttons, badge and pill, panel with header, tab bar, dense
  virtualized data table with sortable header, virtualized live log view that sticks to the newest
  line, stat tile, toast stack, empty state.
- `gallery`: every widget on one screen. Run `cargo run -p gc-ui-kit --example gallery`.

## Tests

`cargo test -p gc-ui-kit` drives the gallery through the accessibility tree with `egui_kittest`; no
GPU is needed. Screenshot tests need a wgpu adapter and live behind a feature:
`UPDATE_SNAPSHOTS=1 cargo test -p gc-ui-kit --features snapshots` writes the images,
`cargo test -p gc-ui-kit --features snapshots` compares them.

## Attribution and licences

Derived from ArtCraft Native, copyright (c) 2026 ArtCraft Team and the ArtCraft
contributors, licensed MIT OR Apache-2.0 (`licenses/ARTCRAFT-LICENSE-MIT`,
`licenses/ARTCRAFT-LICENSE-APACHE`). Derived code:

- `src/theme.rs`: token values, `visuals`, spacing and text styles (ported from `theme.rs`).
- `src/fonts.rs`: variable-font registration (from `theme.rs::install_fonts`).
- `src/widgets/toast.rs`: toast stack structure (from `ui/toast.rs`).
- `src/widgets/button.rs`, `text.rs`: styling and the upper-case mono label approach (from `ui/widgets.rs`).

The other widgets (table, log view, tabs, panel, stat tile, badge, empty state) are new code. The
ArtCraft name and logos are trademarks of the ArtCraft Team and are not used here.

Bundled fonts in `assets/fonts/` are under the SIL Open Font License 1.1, each with its licence text:
Inter (`OFL-Inter.txt`), Archivo (`OFL-Archivo.txt`), Geist Mono (`OFL-GeistMono.txt`), and for the UI
profiles Chakra Petch (`OFL-ChakraPetch.txt`), IBM Plex Sans (`OFL-IBMPlexSans.txt`), IBM Plex Mono
(`OFL-IBMPlexMono.txt`), Oxanium (`OFL-Oxanium.txt`) and Exo 2 (`OFL-Exo2.txt`).

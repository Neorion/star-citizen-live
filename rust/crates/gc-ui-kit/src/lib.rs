//! ArtCraft-style design tokens and shared widgets for the GoonCitizen native UI.
//!
//! * [`theme`]: colour, spacing and type tokens, plus [`theme::apply`] (app) and
//!   [`theme::apply_overlay`] (translucent in-game overlay).
//! * [`widgets`]: buttons, badges, panels, tabs, a virtualized data table and log view, stat tiles
//!   toasts and empty states.
//! * [`names`]: display names for raw Game.log entity ids (instance ids stripped).
//! * [`gallery`]: one function showing every widget, used by the example and the tests.
//!
//! # Attribution
//!
//! The design language, the token values in [`theme`], the font setup in `fonts.rs` and the toast
//! stack in `widgets/toast.rs` are derived from ArtCraft Native (MIT OR Apache-2.0;
//! copyright 2026 ArtCraft Team and the ArtCraft contributors). Their licence texts are in `licenses/`. Bundled fonts (Inter, Archivo, Geist
//! Mono, and for the profiles Chakra Petch, IBM Plex Sans, IBM Plex Mono, Oxanium and Exo 2) are
//! under the SIL Open Font License 1.1; see `assets/fonts/OFL-*.txt`. The remaining
//! widgets are new code written in that style.

pub mod fonts;
pub mod gallery;
pub mod names;
#[cfg(feature = "soft-render")]
pub mod soft_render;
pub mod theme;
pub mod widgets;

/// Port spec this crate implements, relative to `rust/`.
pub const SPEC: &str = "docs/port-specs/screens.md";

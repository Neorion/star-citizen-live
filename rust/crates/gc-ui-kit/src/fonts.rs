//! Bundled fonts, all SIL Open Font License 1.1 (see `assets/fonts/OFL-*.txt`). Variable fonts
//! are pinned to the weights the design uses. Each [`Profile`] maps the same families to its own
//! faces:
//!
//! * Clean: Inter (body), Archivo (display), Geist Mono.
//! * Flight Deck: IBM Plex Sans (body), Chakra Petch (display), IBM Plex Mono.
//! * Hologram: Exo 2 (body), Oxanium (display), IBM Plex Mono.
//! * Bridge: Exo 2 (body and display), Oxanium for labels, IBM Plex Mono for tables.
//!
//! Inter always stays loaded as a last resort for symbols the other faces lack.

use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

use crate::theme::{self, Profile};

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Variable.ttf");
const ARCHIVO: &[u8] = include_bytes!("../assets/fonts/Archivo-Variable.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../assets/fonts/GeistMono-Variable.ttf");
const PLEX_SANS: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Variable.ttf");
const PLEX_MONO: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");
const PLEX_MONO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Medium.ttf");
const PLEX_MONO_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-SemiBold.ttf");
const CHAKRA: &[u8] = include_bytes!("../assets/fonts/ChakraPetch-SemiBold.ttf");
const CHAKRA_BOLD: &[u8] = include_bytes!("../assets/fonts/ChakraPetch-Bold.ttf");
const CHAKRA_REGULAR: &[u8] = include_bytes!("../assets/fonts/ChakraPetch-Regular.ttf");
const OXANIUM: &[u8] = include_bytes!("../assets/fonts/Oxanium-Variable.ttf");
const EXO2: &[u8] = include_bytes!("../assets/fonts/Exo2-Variable.ttf");

type Face<'a> = (&'a str, &'static [u8], &'a [([u8; 4], f32)], FontFamily);

/// Registers the fonts of `profile`. egui's own fonts stay behind ours as a fallback for symbols.
pub fn install(ctx: &egui::Context, profile: Profile) {
    ctx.set_fonts(definitions(profile));
}

/// Last resorts after egui's fonts, for symbols the other faces lack: Inter has `₿`, `●`,
/// `⇤` and `⇥`; egui's Hack has `▸`. Last, so no glyph that already drew changes face.
const LAST_RESORT: [&str; 2] = ["Inter", "Hack"];

const W400: &[([u8; 4], f32)] = &[(*b"wght", 400.0)];
const W500: &[([u8; 4], f32)] = &[(*b"wght", 500.0)];
const W600: &[([u8; 4], f32)] = &[(*b"wght", 600.0)];
const NONE: &[([u8; 4], f32)] = &[];

/// The faces of `profile`, one per family, in the order body, medium, semibold, display,
/// table mono, label mono, bold label mono.
fn faces(profile: Profile) -> [Face<'static>; 7] {
    let fams = [
        FontFamily::Proportional,
        theme::medium(),
        FontFamily::Name("semibold".into()),
        theme::display(),
        FontFamily::Monospace,
        theme::mono(),
        theme::mono_bold(),
    ];
    type Face = (&'static str, &'static [u8], &'static [([u8; 4], f32)]);
    const C0: &[([u8; 4], f32)] = &[(*b"wght", 400.0), (*b"opsz", 14.0)];
    const C1: &[([u8; 4], f32)] = &[(*b"wght", 500.0), (*b"opsz", 14.0)];
    const C2: &[([u8; 4], f32)] = &[(*b"wght", 600.0), (*b"opsz", 14.0)];
    const C3: &[([u8; 4], f32)] = &[(*b"wght", 620.0), (*b"wdth", 118.0)];
    const C4: &[([u8; 4], f32)] = &[(*b"wght", 650.0)];
    const C5: &[([u8; 4], f32)] = &[(*b"wght", 400.0), (*b"wdth", 100.0)];
    const C6: &[([u8; 4], f32)] = &[(*b"wght", 500.0), (*b"wdth", 100.0)];
    const C7: &[([u8; 4], f32)] = &[(*b"wght", 600.0), (*b"wdth", 100.0)];
    const C8: &[([u8; 4], f32)] = &[(*b"wght", 700.0)];
    let pick: [Face; 7] = match profile {
        Profile::Clean => [
            ("Inter", INTER, C0),
            ("Inter-Medium", INTER, C1),
            ("Inter-SemiBold", INTER, C2),
            ("Archivo-Display", ARCHIVO, C3),
            ("GeistMono", GEIST_MONO, W400),
            ("GeistMono-Medium", GEIST_MONO, W500),
            ("GeistMono-SemiBold", GEIST_MONO, C4),
        ],
        Profile::FlightDeck => [
            ("IBMPlexSans", PLEX_SANS, C5),
            ("IBMPlexSans-Medium", PLEX_SANS, C6),
            ("IBMPlexSans-SemiBold", PLEX_SANS, C7),
            ("ChakraPetch-SemiBold", CHAKRA, NONE),
            ("IBMPlexMono", PLEX_MONO, NONE),
            ("ChakraPetch-Regular", CHAKRA_REGULAR, NONE),
            ("ChakraPetch-Bold", CHAKRA_BOLD, NONE),
        ],
        Profile::Hologram => [
            ("Exo2", EXO2, W400),
            ("Exo2-Medium", EXO2, W500),
            ("Exo2-SemiBold", EXO2, W600),
            ("Oxanium-SemiBold", OXANIUM, W600),
            ("IBMPlexMono", PLEX_MONO, NONE),
            ("IBMPlexMono-Medium", PLEX_MONO_MEDIUM, NONE),
            ("IBMPlexMono-SemiBold", PLEX_MONO_SEMIBOLD, NONE),
        ],
        Profile::Bridge => [
            ("Exo2", EXO2, W400),
            ("Exo2-Medium", EXO2, W500),
            ("Exo2-SemiBold", EXO2, W600),
            ("Exo2-Display", EXO2, C4),
            ("IBMPlexMono", PLEX_MONO, NONE),
            ("Oxanium-Medium", OXANIUM, W500),
            ("Oxanium-Bold", OXANIUM, C8),
        ],
    };
    let mut fams = fams.into_iter();
    pick.map(|(name, bytes, coords)| (name, bytes, coords, fams.next().unwrap_or_default()))
}

/// Our faces first in each family, egui's own fonts after them, then [`LAST_RESORT`].
fn definitions(profile: Profile) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallback_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let fallback_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    // Inter is the last resort for symbols in every profile.
    fonts.font_data.insert(
        "Inter".to_owned(),
        Arc::new(FontData::from_static(INTER).tweak(FontTweak {
            coords: VariationCoords::new([(*b"wght", 400.0), (*b"opsz", 14.0)]),
            ..Default::default()
        })),
    );
    const COND: &[([u8; 4], f32)] = &[(*b"wght", 500.0), (*b"wdth", 76.0)];
    const COND_BOLD: &[([u8; 4], f32)] = &[(*b"wght", 680.0), (*b"wdth", 76.0)];
    // The Cockpit's narrow faces are the same in every look.
    let narrow: [Face; 2] = [
        ("Archivo-Cond", ARCHIVO, COND, theme::cond()),
        ("Archivo-CondBold", ARCHIVO, COND_BOLD, theme::cond_bold()),
    ];
    for (name, bytes, coords, family) in faces(profile).into_iter().chain(narrow) {
        let tweak = FontTweak {
            coords: VariationCoords::new(coords.iter().copied()),
            ..Default::default()
        };
        fonts.font_data.insert(
            name.to_owned(),
            Arc::new(FontData::from_static(bytes).tweak(tweak)),
        );
        let fallback = if family == FontFamily::Monospace {
            &fallback_mono
        } else {
            &fallback_prop
        };
        let mut stack = vec![name.to_owned()];
        stack.extend(fallback.iter().cloned());
        for last in LAST_RESORT {
            if !stack.iter().any(|f| f == last) {
                stack.push(last.to_owned());
            }
        }
        fonts.families.insert(family, stack);
    }
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// egui 0.37 stopped turning on `default_fonts` by default. Without it our families
    /// lose egui's own fonts behind ours, and symbols our fonts lack (arrows, emoji) vanish.
    #[test]
    fn egui_fallback_fonts_stay_behind_ours() {
        let defs = definitions(Profile::Clean);
        let prop = defs.families.get(&FontFamily::Proportional).cloned();
        let prop = prop.unwrap_or_default();
        assert!(
            prop.iter().any(|f| f.contains("Emoji")),
            "egui's default emoji fallback is missing: {prop:?}"
        );
        let mono = defs.families.get(&FontFamily::Monospace).cloned();
        assert!(
            mono.is_some_and(|m| m.len() >= 2 && m[0] == "GeistMono"),
            "egui's default monospace fallback is missing"
        );
    }

    /// Symbols the screens draw, in every family they can be drawn in. kittest panics on a
    /// missing glyph since egui 0.37; before that these showed as empty boxes.
    #[test]
    fn screen_symbols_have_a_glyph_in_every_family() {
        for profile in Profile::ALL {
            symbols_have_a_glyph(profile);
        }
    }

    fn symbols_have_a_glyph(profile: Profile) {
        let ctx = egui::Context::default();
        install(&ctx, profile);
        let families = [
            FontFamily::Proportional,
            FontFamily::Monospace,
            theme::medium(),
            FontFamily::Name("semibold".into()),
            theme::display(),
            theme::mono(),
            theme::mono_bold(),
            theme::cond(),
            theme::cond_bold(),
        ];
        for family in families {
            for c in "\u{20bf}\u{25b8}\u{25cf}\u{21e4}\u{21e5}\u{2714}\u{2716}\u{b7}\u{d7}\u{21a9}"
                .chars()
            {
                let id = egui::FontId::new(14.0, family.clone());
                assert!(
                    ctx.fonts_mut(|f| f.has_glyph(&id, c)),
                    "no glyph for {c:?} (U+{:04X}) in {family:?} ({profile:?})",
                    c as u32
                );
            }
        }
    }
}

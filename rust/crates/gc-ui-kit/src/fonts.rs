//! Bundled fonts: Inter (body), Archivo (display) and Geist Mono, all SIL Open Font License 1.1
//! (see `assets/fonts/OFL-*.txt`). Variable fonts are pinned to the weights the design uses.

use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

use crate::theme;

const INTER: &[u8] = include_bytes!("../assets/fonts/Inter-Variable.ttf");
const ARCHIVO: &[u8] = include_bytes!("../assets/fonts/Archivo-Variable.ttf");
const GEIST_MONO: &[u8] = include_bytes!("../assets/fonts/GeistMono-Variable.ttf");

type Face<'a> = (&'a str, &'static [u8], &'a [([u8; 4], f32)], FontFamily);

/// Registers the fonts. egui's own fonts stay behind ours as a fallback for symbols.
pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(definitions());
}

/// Last resorts after egui's fonts, for symbols the other faces lack: Inter has `₿`, `●`,
/// `⇤` and `⇥`; egui's Hack has `▸`. Last, so no glyph that already drew changes face.
const LAST_RESORT: [&str; 2] = ["Inter", "Hack"];

/// Our faces first in each family, egui's own fonts after them, then [`LAST_RESORT`].
fn definitions() -> FontDefinitions {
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
    let faces: [Face<'_>; 7] = [
        (
            "Inter",
            INTER,
            &[(*b"wght", 400.0), (*b"opsz", 14.0)],
            FontFamily::Proportional,
        ),
        (
            "Inter-Medium",
            INTER,
            &[(*b"wght", 500.0), (*b"opsz", 14.0)],
            theme::medium(),
        ),
        (
            "Inter-SemiBold",
            INTER,
            &[(*b"wght", 600.0), (*b"opsz", 14.0)],
            FontFamily::Name("semibold".into()),
        ),
        (
            "Archivo-Display",
            ARCHIVO,
            &[(*b"wght", 620.0), (*b"wdth", 118.0)],
            theme::display(),
        ),
        (
            "GeistMono",
            GEIST_MONO,
            &[(*b"wght", 400.0)],
            FontFamily::Monospace,
        ),
        (
            "GeistMono-Medium",
            GEIST_MONO,
            &[(*b"wght", 500.0)],
            theme::mono(),
        ),
        (
            "GeistMono-SemiBold",
            GEIST_MONO,
            &[(*b"wght", 650.0)],
            theme::mono_bold(),
        ),
    ];
    for (name, bytes, coords, family) in faces {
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
        let defs = definitions();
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
        let ctx = egui::Context::default();
        install(&ctx);
        let families = [
            FontFamily::Proportional,
            FontFamily::Monospace,
            theme::medium(),
            FontFamily::Name("semibold".into()),
            theme::display(),
            theme::mono(),
            theme::mono_bold(),
        ];
        for family in families {
            for c in "\u{20bf}\u{25b8}\u{25cf}\u{21e4}\u{21e5}\u{2714}\u{2716}\u{b7}\u{d7}\u{21a9}"
                .chars()
            {
                let id = egui::FontId::new(14.0, family.clone());
                assert!(
                    ctx.fonts_mut(|f| f.has_glyph(&id, c)),
                    "no glyph for {c:?} (U+{:04X}) in {family:?}",
                    c as u32
                );
            }
        }
    }
}

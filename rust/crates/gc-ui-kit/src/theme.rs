//! Design tokens and the one function that applies them to an [`egui::Context`].
//!
//! Derived from ArtCraft Native's `theme.rs` (MIT OR Apache-2.0, see `licenses/`): near-black
//! surfaces, 15 % white hairlines, 3 px corners and a 34 px control height. The brand blue is
//! reserved for primary actions. GoonCitizen adds status colours and a translucent overlay variant.

use egui::theme::{DefaultStyle, StyleProvider};
use egui::widget_style::{StyleArgs, TextEditStyle};
use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};

const fn hex(rgb: u32) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

const fn alpha(rgb: u32, a: u8) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

/// Page background.
pub const BG: Color32 = hex(0x121316);
/// Top bars, modals and panels.
pub const PANEL: Color32 = hex(0x101014);
/// Controls, cards and menus.
pub const CONTROLS: Color32 = hex(0x1e1f22);
/// Wells and inputs.
pub const SUNKEN: Color32 = hex(0x060607);

/// Body text.
pub const INK: Color32 = hex(0xf2f1ee);
/// Emphasised text.
pub const INK_STRONG: Color32 = Color32::WHITE;
/// Secondary text (60 % ink).
pub const MUTED: Color32 = alpha(0xf2f1ee, 153);
/// Tertiary text and idle icons (50 % ink).
pub const DIM: Color32 = alpha(0xf2f1ee, 128);
/// Captions and counters (40 % ink).
pub const FAINT: Color32 = alpha(0xf2f1ee, 102);

/// Every hairline (15 % white).
pub const LINE: Color32 = alpha(0xffffff, 38);
/// Outlined buttons (40 % ink).
pub const LINE_STRONG: Color32 = alpha(0xf2f1ee, 102);
/// Quiet fills (5 % white), used for striped rows.
pub const WASH: Color32 = alpha(0xffffff, 13);
/// Selected rows (8 % white).
pub const WASH_SELECTED: Color32 = alpha(0xffffff, 20);
/// Hovered rows (10 % white).
pub const WASH_HOVER: Color32 = alpha(0xffffff, 26);

/// The brand blue. Primary actions only.
pub const ACCENT: Color32 = hex(0x2d81ff);
/// Primary action while hovered.
pub const ACCENT_HOVER: Color32 = hex(0x59a7ff);
/// Blue text and focus rings.
pub const ACCENT_INK: Color32 = hex(0x74aaff);

/// Hostile contacts.
pub const HOSTILE: Color32 = hex(0xf04848);
/// Friendly contacts.
pub const FRIENDLY: Color32 = hex(0x2dd4bf);
/// Neutral or unknown contacts.
pub const NEUTRAL: Color32 = hex(0x9aa3b2);
/// Crimestat flag.
pub const CRIMESTAT: Color32 = hex(0xff7a33);
/// Success.
pub const SUCCESS: Color32 = hex(0x3fb950);
/// Warning.
pub const WARNING: Color32 = hex(0xffc14d);
/// Something read from a screenshot (a soft violet). Always with words.
pub const SHOT: Color32 = hex(0xb69cff);

/// 3 px corners on anything pressable.
pub const RADIUS: CornerRadius = CornerRadius::same(3);
/// Height of controls.
pub const CONTROL_H: f32 = 34.0;
/// Fixed height of a dense table or log row.
pub const ROW_H: f32 = 26.0;
/// Size of upper-case mono labels.
pub const HUD_SIZE: f32 = 11.0;
/// Letter spacing of mono labels (0.12 em).
pub const LABEL_SPACING: f32 = HUD_SIZE * 0.12;

/// Overlay text (matches the legacy overlay's `#e8edf5`).
pub const OVERLAY_INK: Color32 = hex(0xe8edf5);
/// Overlay secondary text (legacy `#9aa3b2`).
pub const OVERLAY_MUTED: Color32 = hex(0x9aa3b2);
/// Translucent overlay background: near-black at about 45 % opacity so it stays legible over the game.
pub const OVERLAY_BG: Color32 = alpha(0x080a0e, 115);
/// Overlay hairline (legacy 5 % white, nudged up for visibility).
pub const OVERLAY_LINE: Color32 = alpha(0xffffff, 20);

/// Contact and result states that carry a colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Hostile,
    Friendly,
    Neutral,
    Crimestat,
    Success,
    Warning,
}

impl Status {
    /// Every status, in display order.
    pub const ALL: [Status; 6] = [
        Status::Hostile,
        Status::Friendly,
        Status::Neutral,
        Status::Crimestat,
        Status::Success,
        Status::Warning,
    ];

    /// The status colour.
    pub fn color(self) -> Color32 {
        match self {
            Status::Hostile => HOSTILE,
            Status::Friendly => FRIENDLY,
            Status::Neutral => NEUTRAL,
            Status::Crimestat => CRIMESTAT,
            Status::Success => SUCCESS,
            Status::Warning => WARNING,
        }
    }

    /// A short human label.
    pub fn label(self) -> &'static str {
        match self {
            Status::Hostile => "Hostile",
            Status::Friendly => "Friendly",
            Status::Neutral => "Neutral",
            Status::Crimestat => "Crimestat",
            Status::Success => "Success",
            Status::Warning => "Warning",
        }
    }
}

/// A one-pixel hairline stroke.
pub fn hairline() -> Stroke {
    Stroke::new(1.0, LINE)
}

/// `c` at `a` (0 to 1) of its opacity.
pub fn fade(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// Paints `fg` over the opaque colour `bg`.
pub fn blend(bg: Color32, fg: Color32) -> Color32 {
    let a = fg.a() as f32 / 255.0;
    let mix = |b: u8, f: u8| (b as f32 * (1.0 - a) + f as f32 * a).round() as u8;
    let fg = fg.to_srgba_unmultiplied();
    Color32::from_rgb(mix(bg.r(), fg[0]), mix(bg.g(), fg[1]), mix(bg.b(), fg[2]))
}

/// The shadow under menus, modals and toasts.
pub fn shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(140),
    }
}

/// Inter 500.
pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

/// Archivo display face for headings.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

/// Geist Mono 500 for labels.
pub fn mono() -> FontFamily {
    FontFamily::Name("mono".into())
}

/// Geist Mono 600+ for section labels and buttons.
pub fn mono_bold() -> FontFamily {
    FontFamily::Name("mono-bold".into())
}

/// Which look [`apply`] installs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// Opaque app surfaces.
    App,
    /// Translucent, compact surfaces for the in-game overlay.
    Overlay,
}

fn visuals(variant: Variant) -> Visuals {
    let overlay = variant == Variant::Overlay;
    let mut v = Visuals::dark();
    v.panel_fill = if overlay { Color32::TRANSPARENT } else { BG };
    v.window_fill = if overlay { OVERLAY_BG } else { PANEL };
    v.extreme_bg_color = if overlay {
        fade(Color32::BLACK, 0.4)
    } else {
        SUNKEN
    };
    v.text_edit_bg_color = Some(Color32::TRANSPARENT);
    v.faint_bg_color = if overlay { OVERLAY_LINE } else { CONTROLS };
    v.code.bg_color = SUNKEN;
    v.window_stroke = if overlay {
        Stroke::new(1.0, OVERLAY_LINE)
    } else {
        hairline()
    };
    v.window_corner_radius = RADIUS;
    v.menu_corner_radius = RADIUS;
    v.window_shadow = if overlay {
        egui::epaint::Shadow::NONE
    } else {
        shadow()
    };
    v.popup_shadow = shadow();
    v.override_text_color = Some(if overlay { OVERLAY_INK } else { INK });
    v.hyperlink_color = ACCENT_INK;
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    v.text_cursor.stroke = Stroke::new(1.5, Color32::WHITE);
    v.warn_fg_color = WARNING;
    v.error_fg_color = HOSTILE;
    v.grid.striped = false;
    v.table.striped = false;
    let (idle, line) = if overlay {
        (OVERLAY_LINE, OVERLAY_LINE)
    } else {
        (CONTROLS, LINE)
    };
    for (w, fill, stroke, fg) in [
        (&mut v.widgets.noninteractive, idle, line, MUTED),
        (&mut v.widgets.inactive, idle, line, INK),
        (&mut v.widgets.hovered, WASH_HOVER, LINE_STRONG, INK_STRONG),
        (&mut v.widgets.active, WASH_HOVER, LINE_STRONG, INK_STRONG),
        (&mut v.widgets.open, WASH_HOVER, LINE_STRONG, INK_STRONG),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
        w.corner_radius = RADIUS;
        w.fg_stroke = Stroke::new(1.0, fg);
        w.expansion = 0.0;
    }
    v
}

/// Installs the fonts, colours and spacing of the opaque app look. The app is dark only.
///
/// Call it once at start-up (for eframe, in the creation callback). egui applies new fonts on the
/// next frame, so do not draw text in the display or mono families in the same frame.
pub fn apply(ctx: &egui::Context) {
    apply_variant(ctx, Variant::App);
}

/// Installs the translucent, compact overlay look.
pub fn apply_overlay(ctx: &egui::Context) {
    apply_variant(ctx, Variant::Overlay);
}

/// Text fields as the app was designed (egui 0.36): 4 px at the sides, 2 px above and below,
/// no minimum height. egui 0.37 moved to the button padding and the full control height.
/// Everything else (colours, stroke, focus outline) is egui's default text field style.
struct CompactTextEdit;

impl StyleProvider<TextEditStyle> for CompactTextEdit {
    fn style(&mut self, args: &StyleArgs<'_>) -> TextEditStyle {
        let mut style: TextEditStyle = DefaultStyle.style(args);
        let frame = style.atom_layout.frame;
        let expansion = args.style.visuals.widgets.state(args.state).expansion;
        style.atom_layout.frame = egui::Frame {
            inner_margin: egui::Margin::symmetric(4, 2),
            outer_margin: egui::Margin::ZERO,
            stroke: Stroke::NONE,
            ..frame
        }
        .apply_stroke_and_expansion_without_layout_shift(frame.stroke, expansion);
        style.atom_layout.min_size = egui::Vec2::ZERO;
        style
    }
}

/// Installs `variant`.
pub fn apply_variant(ctx: &egui::Context, variant: Variant) {
    crate::fonts::install(ctx);
    ctx.replace_widget_theme::<TextEditStyle>(CompactTextEdit);
    ctx.set_visuals_of(egui::Theme::Dark, visuals(variant));
    ctx.set_theme(egui::ThemePreference::Dark);
    let compact = variant == Variant::Overlay;
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, if compact { 4.0 } else { 6.0 });
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = if compact { 26.0 } else { CONTROL_H };
        style.spacing.menu_margin = egui::Margin::same(4);
        style.spacing.window_margin = egui::Margin::same(if compact { 8 } else { 16 });
        style.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 8.0,
            floating: true,
            ..egui::style::ScrollStyle::thin()
        };
        let body = if compact { 12.5 } else { 14.0 };
        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(if compact { 16.0 } else { 24.0 }, display()),
            ),
            (TextStyle::Body, FontId::new(body, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(body, medium())),
            (
                TextStyle::Small,
                FontId::new(12.0, FontFamily::Proportional),
            ),
            (
                TextStyle::Monospace,
                FontId::new(13.0, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}

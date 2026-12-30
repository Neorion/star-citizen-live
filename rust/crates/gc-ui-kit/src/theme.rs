//! Design tokens and the one function that applies them to an [`egui::Context`].
//!
//! Derived from ArtCraft Native's `theme.rs` (MIT OR Apache-2.0, see `licenses/`): near-black
//! surfaces, 15 % white hairlines, 3 px corners and a 34 px control height. The brand blue is
//! reserved for primary actions. GoonCitizen adds status colours and a translucent overlay variant.

use egui::theme::{DefaultStyle, StyleProvider};
use egui::widget_style::{StyleArgs, TextEditStyle};
use std::cell::Cell;

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Visuals};

const fn hex(rgb: u32) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

const fn alpha(rgb: u32, a: u8) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgba_unmultiplied_const(r, g, b, a)
}

/// The four looks a user can pick in Settings › Appearance. [`Profile::Clean`] is the original
/// design; the other three are original game-style skins (no game art, logos or fonts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Profile {
    /// The original look: near-black surfaces, hairlines, brand blue. No motion.
    #[default]
    Clean,
    /// Cockpit panel: cut corners, amber readouts, segmented bars. Only alert lamps blink.
    FlightDeck,
    /// Glass panels, cyan glow, corner brackets, scan lines and a slow light sweep.
    Hologram,
    /// Hologram plus a drifting star field, a start-up sequence and a chosen accent colour.
    Bridge,
}

impl Profile {
    /// Every profile, plainest first.
    pub const ALL: [Profile; 4] = [
        Profile::Clean,
        Profile::FlightDeck,
        Profile::Hologram,
        Profile::Bridge,
    ];

    /// The name shown in Settings.
    pub fn label(self) -> &'static str {
        match self {
            Profile::Clean => "Clean",
            Profile::FlightDeck => "Flight Deck",
            Profile::Hologram => "Hologram",
            Profile::Bridge => "Bridge",
        }
    }

    /// One line for Settings.
    pub fn blurb(self) -> &'static str {
        match self {
            Profile::Clean => "The original look. No motion.",
            Profile::FlightDeck => {
                "Cockpit panels, cut corners, amber readouts. Only alert lamps blink."
            }
            Profile::Hologram => "Glass panels, cyan glow, scan lines and a slow light sweep.",
            Profile::Bridge => {
                "Hologram plus a moving star field, a start-up sequence and your accent colour."
            }
        }
    }

    /// The id stored in settings (stable; do not rename).
    pub fn id(self) -> &'static str {
        match self {
            Profile::Clean => "clean",
            Profile::FlightDeck => "flight-deck",
            Profile::Hologram => "hologram",
            Profile::Bridge => "bridge",
        }
    }

    /// The profile stored under `id`; unknown ids fall back to [`Profile::Clean`].
    pub fn from_id(id: &str) -> Profile {
        Profile::ALL
            .into_iter()
            .find(|p| p.id() == id)
            .unwrap_or_default()
    }
}

/// The accent colours Bridge offers (amber first, the default).
pub const BRIDGE_ACCENTS: [(&str, Color32); 4] = [
    ("Amber", hex(0xf5b041)),
    ("Cyan", hex(0x39d0ff)),
    ("Violet", hex(0xb388ff)),
    ("Teal", hex(0x5eead4)),
];

/// Every colour token, plus the corner radius. One per [`Profile`]; read through the functions
/// below ([`ink`], [`line`], ...), which return the active profile's value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Page background.
    pub bg: Color32,
    /// Top bars, modals and panels.
    pub panel: Color32,
    /// Controls, cards and menus.
    pub controls: Color32,
    /// Wells and inputs.
    pub sunken: Color32,
    /// Body text.
    pub ink: Color32,
    /// Emphasised text.
    pub ink_strong: Color32,
    /// Secondary text.
    pub muted: Color32,
    /// Tertiary text and idle icons.
    pub dim: Color32,
    /// Captions and counters.
    pub faint: Color32,
    /// Every hairline.
    pub line: Color32,
    /// Outlined buttons.
    pub line_strong: Color32,
    /// Quiet fills, used for striped rows.
    pub wash: Color32,
    /// Selected rows.
    pub wash_selected: Color32,
    /// Hovered rows.
    pub wash_hover: Color32,
    /// The accent. Primary actions only.
    pub accent: Color32,
    /// Primary action while hovered.
    pub accent_hover: Color32,
    /// Accent text and focus rings.
    pub accent_ink: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    /// Section labels.
    pub label: Color32,
    /// Hostile contacts.
    pub hostile: Color32,
    /// Friendly contacts.
    pub friendly: Color32,
    /// Neutral or unknown contacts.
    pub neutral: Color32,
    /// Crimestat flag.
    pub crimestat: Color32,
    /// Success.
    pub success: Color32,
    /// Warning.
    pub warning: Color32,
    /// Something read from a screenshot. Always with words.
    pub shot: Color32,
    /// Overlay text.
    pub overlay_ink: Color32,
    /// Overlay secondary text.
    pub overlay_muted: Color32,
    /// Translucent overlay background.
    pub overlay_bg: Color32,
    /// Overlay hairline.
    pub overlay_line: Color32,
    /// Corner radius on anything pressable, in points.
    pub radius: u8,
}

impl Palette {
    /// The original palette (ArtCraft Native's tokens plus GoonCitizen's status colours), with
    /// captions raised from 40 % to about 50 % ink so they read at roughly 4.5 to 1.
    pub fn clean() -> Palette {
        Palette {
            bg: hex(0x121316),
            panel: hex(0x101014),
            controls: hex(0x1e1f22),
            sunken: hex(0x060607),
            ink: hex(0xf2f1ee),
            ink_strong: Color32::WHITE,
            muted: alpha(0xf2f1ee, 153),
            dim: alpha(0xf2f1ee, 128),
            faint: alpha(0xf2f1ee, 126),
            line: alpha(0xffffff, 38),
            line_strong: alpha(0xf2f1ee, 102),
            wash: alpha(0xffffff, 13),
            wash_selected: alpha(0xffffff, 20),
            wash_hover: alpha(0xffffff, 26),
            accent: hex(0x2d81ff),
            accent_hover: hex(0x59a7ff),
            accent_ink: hex(0x74aaff),
            on_accent: Color32::WHITE,
            label: fade(hex(0xf2f1ee), 0.5),
            hostile: hex(0xf04848),
            friendly: hex(0x2dd4bf),
            neutral: hex(0x9aa3b2),
            crimestat: hex(0xff7a33),
            success: hex(0x3fb950),
            warning: hex(0xffc14d),
            shot: hex(0xb69cff),
            overlay_ink: hex(0xe8edf5),
            overlay_muted: hex(0x9aa3b2),
            overlay_bg: alpha(0x080a0e, 115),
            overlay_line: alpha(0xffffff, 20),
            radius: 3,
        }
    }

    /// Cockpit panel: graphite, amber labels and accent, square corners.
    pub fn flight_deck() -> Palette {
        Palette {
            bg: hex(0x0b0d0f),
            panel: hex(0x111417),
            controls: hex(0x171b1f),
            sunken: hex(0x07090a),
            ink: hex(0xece7d9),
            ink_strong: hex(0xfff8e8),
            muted: alpha(0xece7d9, 184),
            dim: alpha(0xece7d9, 150),
            faint: alpha(0xece7d9, 136),
            line: hex(0x323a42),
            line_strong: hex(0x5a646e),
            wash: alpha(0xffb000, 12),
            wash_selected: alpha(0xffb000, 28),
            wash_hover: alpha(0xffb000, 36),
            accent: hex(0xffb000),
            accent_hover: hex(0xffc640),
            accent_ink: hex(0xffc24d),
            on_accent: hex(0x141414),
            label: hex(0xffb000),
            hostile: hex(0xff5a45),
            friendly: hex(0x5eead4),
            neutral: hex(0xa8a397),
            crimestat: hex(0xff7a33),
            success: hex(0x4ade80),
            warning: hex(0xffcc33),
            shot: hex(0xc4a7ff),
            overlay_ink: hex(0xece7d9),
            overlay_muted: hex(0xb3ad9e),
            overlay_bg: alpha(0x0b0d0f, 140),
            overlay_line: alpha(0xffb000, 40),
            radius: 0,
        }
    }

    /// Glass: deep navy, cyan lines and accent, translucent cards.
    pub fn hologram() -> Palette {
        Palette {
            bg: hex(0x03070c),
            panel: alpha(0x07131f, 245),
            controls: alpha(0x38c8ff, 16),
            sunken: alpha(0x010409, 220),
            ink: hex(0xe2f7ff),
            ink_strong: Color32::WHITE,
            muted: alpha(0xc4eafa, 199),
            dim: alpha(0xc4eafa, 160),
            faint: alpha(0xc4eafa, 140),
            line: alpha(0x5ad2ff, 90),
            line_strong: alpha(0x5ad2ff, 150),
            wash: alpha(0x39d0ff, 14),
            wash_selected: alpha(0x39d0ff, 34),
            wash_hover: alpha(0x39d0ff, 44),
            accent: hex(0x39d0ff),
            accent_hover: hex(0x7ce0ff),
            accent_ink: hex(0x6fdcff),
            on_accent: hex(0x021018),
            label: hex(0x6fdcff),
            hostile: hex(0xff5c7a),
            friendly: hex(0x3ee6a8),
            neutral: hex(0x9fb6c4),
            crimestat: hex(0xff8a4c),
            success: hex(0x3ee6a8),
            warning: hex(0xffd166),
            shot: hex(0xc3a6ff),
            overlay_ink: hex(0xe2f7ff),
            overlay_muted: alpha(0xc4eafa, 199),
            overlay_bg: alpha(0x03070c, 130),
            overlay_line: alpha(0x5ad2ff, 60),
            radius: 2,
        }
    }

    /// Bridge: violet-black glass under a star field, lines and labels in `accent`.
    pub fn bridge(accent: Color32) -> Palette {
        let light = lerp(accent, Color32::WHITE, 0.3);
        let a = |k: u8| fade(accent, k as f32 / 255.0);
        Palette {
            bg: hex(0x05040b),
            panel: alpha(0x0d0a1c, 235),
            controls: alpha(0x16122c, 150),
            sunken: alpha(0x020108, 200),
            ink: hex(0xfff7ea),
            ink_strong: Color32::WHITE,
            muted: alpha(0xfff7ea, 190),
            dim: alpha(0xfff7ea, 150),
            faint: alpha(0xfff7ea, 132),
            line: a(107),
            line_strong: a(170),
            wash: a(14),
            wash_selected: a(34),
            wash_hover: a(44),
            accent,
            accent_hover: light,
            accent_ink: light,
            on_accent: hex(0x0b0716),
            label: accent,
            hostile: hex(0xfb7185),
            friendly: hex(0x5eead4),
            neutral: hex(0xa9a3c2),
            crimestat: hex(0xff8a4c),
            success: hex(0x5eead4),
            warning: hex(0xfbbf24),
            shot: hex(0xc4b5fd),
            overlay_ink: hex(0xfff7ea),
            overlay_muted: alpha(0xfff7ea, 190),
            overlay_bg: alpha(0x05040b, 130),
            overlay_line: a(70),
            radius: 4,
        }
    }
}

/// Decorations a profile adds on top of its colours. All off for [`Profile::Clean`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Effects {
    /// Cut corners of this size on panels and tiles (0 for none).
    pub chamfer: f32,
    /// A coloured glow around panels and tiles.
    pub glow: Option<Color32>,
    /// Corner brackets in this colour on panels and tiles.
    pub brackets: Option<Color32>,
    /// Gauges drawn as segments instead of one bar.
    pub segmented: bool,
    /// A soft halo behind big numbers.
    pub text_glow: bool,
    /// Faint horizontal scan lines over the window.
    pub scan_lines: bool,
    /// A slow band of light that sweeps down the window (motion).
    pub sweep: bool,
    /// A drifting star field and nebula behind everything (motion).
    pub stars: bool,
    /// A short start-up sequence when the profile is switched on (motion).
    pub boot: bool,
}

impl Effects {
    /// The decorations of `profile`.
    pub fn of(profile: Profile, accent: Color32) -> Effects {
        match profile {
            Profile::Clean => Effects::default(),
            Profile::FlightDeck => Effects {
                chamfer: 10.0,
                segmented: true,
                ..Effects::default()
            },
            Profile::Hologram => Effects {
                glow: Some(alpha(0x39d0ff, 46)),
                brackets: Some(hex(0x6fdcff)),
                text_glow: true,
                scan_lines: true,
                sweep: true,
                ..Effects::default()
            },
            Profile::Bridge => Effects {
                glow: Some(fade(accent, 0.2)),
                brackets: Some(accent),
                text_glow: true,
                scan_lines: true,
                sweep: true,
                stars: true,
                boot: true,
                ..Effects::default()
            },
        }
    }
}

/// The active look: profile, colours, decorations and whether things may move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The profile picked.
    pub profile: Profile,
    /// Its colours.
    pub palette: Palette,
    /// Its decorations.
    pub effects: Effects,
    /// Whether animation may run now (off when the user asked for less motion, or the
    /// window is not in front).
    pub motion: bool,
    /// Whether the in-game overlay takes the profile's colours (off: the original overlay).
    pub overlay_themed: bool,
    /// The user asked for less motion: nothing animates, alert lamps stay lit instead of
    /// blinking.
    pub reduce_motion: bool,
}

impl Look {
    /// `profile` with its own accent (Bridge uses `accent`), motion allowed, plain overlay.
    pub fn new(profile: Profile, accent: Color32) -> Look {
        let palette = match profile {
            Profile::Clean => Palette::clean(),
            Profile::FlightDeck => Palette::flight_deck(),
            Profile::Hologram => Palette::hologram(),
            Profile::Bridge => Palette::bridge(accent),
        };
        Look {
            profile,
            palette,
            effects: Effects::of(profile, accent),
            motion: true,
            overlay_themed: false,
            reduce_motion: false,
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Look::new(Profile::Clean, BRIDGE_ACCENTS[0].1)
    }
}

thread_local! {
    // The UI runs on one thread (the overlay viewport too), so a thread-local is enough and lets
    // tests on parallel threads use different profiles.
    static LOOK: Cell<Look> = Cell::new(Look::default());
}

/// The active look.
pub fn look() -> Look {
    LOOK.with(Cell::get)
}

/// Makes `look` active for colours read from now on. Call [`apply`] (or [`set_look_and_apply`])
/// as well so egui's own widgets and the fonts follow.
pub fn set_look(look: Look) {
    LOOK.with(|l| l.set(look));
}

/// Makes `look` active and reinstalls egui's visuals and the fonts for it. Fonts change on the
/// next frame.
pub fn set_look_and_apply(ctx: &egui::Context, look: Look) {
    let old = self::look();
    set_look(look);
    if old.profile != look.profile || old.palette != look.palette {
        apply(ctx);
    }
}

/// Lets animation run (or not) without touching anything else.
pub fn set_motion(on: bool) {
    LOOK.with(|l| {
        let mut look = l.get();
        look.motion = on;
        l.set(look);
    });
}

/// The active profile.
pub fn profile() -> Profile {
    look().profile
}

/// The active decorations.
pub fn effects() -> Effects {
    look().effects
}

/// Whether decorative animation may run now (the profile has some, the user allows motion
/// and the window is in front).
pub fn motion() -> bool {
    let l = look();
    l.motion && !l.reduce_motion
}

/// Whether the user asked for less motion (alert lamps stay lit instead of blinking).
pub fn reduce_motion() -> bool {
    look().reduce_motion
}

fn pal() -> Palette {
    look().palette
}

macro_rules! tokens {
    ($($(#[$m:meta])* $name:ident),* $(,)?) => {
        $( $(#[$m])* pub fn $name() -> Color32 { pal().$name } )*
    };
}

tokens! {
    /// Page background.
    bg,
    /// Top bars, modals and panels.
    panel,
    /// Controls, cards and menus.
    controls,
    /// Wells and inputs.
    sunken,
    /// Body text.
    ink,
    /// Emphasised text.
    ink_strong,
    /// Secondary text.
    muted,
    /// Tertiary text and idle icons.
    dim,
    /// Captions and counters.
    faint,
    /// Every hairline.
    line,
    /// Outlined buttons.
    line_strong,
    /// Quiet fills, used for striped rows.
    wash,
    /// Selected rows.
    wash_selected,
    /// Hovered rows.
    wash_hover,
    /// The accent. Primary actions only.
    accent,
    /// Primary action while hovered.
    accent_hover,
    /// Accent text and focus rings.
    accent_ink,
    /// Text on an accent fill.
    on_accent,
    /// Section labels.
    label,
    /// Hostile contacts.
    hostile,
    /// Friendly contacts.
    friendly,
    /// Neutral or unknown contacts.
    neutral,
    /// Crimestat flag.
    crimestat,
    /// Success.
    success,
    /// Warning.
    warning,
    /// Something read from a screenshot (a soft violet). Always with words.
    shot,
}

fn overlay_pal() -> Palette {
    let l = look();
    if l.overlay_themed {
        l.palette
    } else {
        Palette::clean()
    }
}

/// Overlay text (the original overlay's `#e8edf5` unless overlay effects are on).
pub fn overlay_ink() -> Color32 {
    overlay_pal().overlay_ink
}

/// Overlay secondary text.
pub fn overlay_muted() -> Color32 {
    overlay_pal().overlay_muted
}

/// Translucent overlay background, legible over the game.
pub fn overlay_bg() -> Color32 {
    overlay_pal().overlay_bg
}

/// Overlay hairline.
pub fn overlay_line() -> Color32 {
    overlay_pal().overlay_line
}

/// Corners on anything pressable (3 px in Clean).
pub fn radius() -> CornerRadius {
    CornerRadius::same(pal().radius)
}

/// Height of controls.
pub const CONTROL_H: f32 = 34.0;
/// Fixed height of a dense table or log row.
pub const ROW_H: f32 = 26.0;
/// Size of upper-case mono labels.
pub const HUD_SIZE: f32 = 11.0;
/// Letter spacing of mono labels (0.12 em).
pub const LABEL_SPACING: f32 = HUD_SIZE * 0.12;

/// `a` moved toward `b` by `t` (0 to 1), in gamma space.
pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(
        m(a.r(), b.r()),
        m(a.g(), b.g()),
        m(a.b(), b.b()),
        m(a.a(), b.a()),
    )
}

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
            Status::Hostile => hostile(),
            Status::Friendly => friendly(),
            Status::Neutral => neutral(),
            Status::Crimestat => crimestat(),
            Status::Success => success(),
            Status::Warning => warning(),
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
    Stroke::new(1.0, line())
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

/// Archivo 500, condensed: names and values on the Cockpit. The same in every look.
pub fn cond() -> FontFamily {
    FontFamily::Name("cond".into())
}

/// Archivo 700, condensed: titles and big numbers on the Cockpit.
pub fn cond_bold() -> FontFamily {
    FontFamily::Name("cond-bold".into())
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
    v.panel_fill = if overlay || effects().stars {
        // Bridge paints its own backdrop (colour, nebula, stars) under the panels.
        Color32::TRANSPARENT
    } else {
        bg()
    };
    v.window_fill = if overlay { overlay_bg() } else { panel() };
    v.extreme_bg_color = if overlay {
        fade(Color32::BLACK, 0.4)
    } else {
        sunken()
    };
    v.text_edit_bg_color = Some(Color32::TRANSPARENT);
    v.faint_bg_color = if overlay { overlay_line() } else { controls() };
    v.code.bg_color = sunken();
    v.window_stroke = if overlay {
        Stroke::new(1.0, overlay_line())
    } else {
        hairline()
    };
    v.window_corner_radius = radius();
    v.menu_corner_radius = radius();
    v.window_shadow = if overlay {
        egui::epaint::Shadow::NONE
    } else {
        shadow()
    };
    v.popup_shadow = shadow();
    v.override_text_color = Some(if overlay { overlay_ink() } else { ink() });
    v.hyperlink_color = accent_ink();
    if profile() == Profile::Clean {
        v.selection.bg_fill = accent();
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    } else {
        // Light accents (amber, cyan) would hide white text: tint instead of fill.
        v.selection.bg_fill = fade(accent(), 0.45);
        v.selection.stroke = Stroke::new(1.0, ink_strong());
    }
    v.text_cursor.stroke = Stroke::new(1.5, Color32::WHITE);
    v.warn_fg_color = warning();
    v.error_fg_color = hostile();
    v.grid.striped = false;
    v.table.striped = false;
    let (idle, hair) = if overlay {
        (overlay_line(), overlay_line())
    } else {
        (controls(), line())
    };
    for (w, fill, stroke, fg) in [
        (&mut v.widgets.noninteractive, idle, hair, muted()),
        (&mut v.widgets.inactive, idle, hair, ink()),
        (
            &mut v.widgets.hovered,
            wash_hover(),
            line_strong(),
            ink_strong(),
        ),
        (
            &mut v.widgets.active,
            wash_hover(),
            line_strong(),
            ink_strong(),
        ),
        (
            &mut v.widgets.open,
            wash_hover(),
            line_strong(),
            ink_strong(),
        ),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
        w.corner_radius = radius();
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
    crate::fonts::install(ctx, profile());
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Clean is the original design. Only the caption colour moved (40 % to about 50 % ink) so
    /// it reads at about 4.5 to 1; every other token is the value it had as a constant.
    #[test]
    fn clean_keeps_the_original_tokens() {
        let p = Palette::clean();
        let original = [
            (p.bg, hex(0x121316)),
            (p.panel, hex(0x101014)),
            (p.controls, hex(0x1e1f22)),
            (p.sunken, hex(0x060607)),
            (p.ink, hex(0xf2f1ee)),
            (p.ink_strong, Color32::WHITE),
            (p.muted, alpha(0xf2f1ee, 153)),
            (p.dim, alpha(0xf2f1ee, 128)),
            (p.line, alpha(0xffffff, 38)),
            (p.line_strong, alpha(0xf2f1ee, 102)),
            (p.wash, alpha(0xffffff, 13)),
            (p.wash_selected, alpha(0xffffff, 20)),
            (p.wash_hover, alpha(0xffffff, 26)),
            (p.accent, hex(0x2d81ff)),
            (p.accent_hover, hex(0x59a7ff)),
            (p.accent_ink, hex(0x74aaff)),
            (p.on_accent, Color32::WHITE),
            (p.label, fade(hex(0xf2f1ee), 0.5)),
            (p.hostile, hex(0xf04848)),
            (p.friendly, hex(0x2dd4bf)),
            (p.neutral, hex(0x9aa3b2)),
            (p.crimestat, hex(0xff7a33)),
            (p.success, hex(0x3fb950)),
            (p.warning, hex(0xffc14d)),
            (p.shot, hex(0xb69cff)),
            (p.overlay_ink, hex(0xe8edf5)),
            (p.overlay_muted, hex(0x9aa3b2)),
            (p.overlay_bg, alpha(0x080a0e, 115)),
            (p.overlay_line, alpha(0xffffff, 20)),
        ];
        for (i, (now, was)) in original.into_iter().enumerate() {
            assert_eq!(now, was, "token {i}");
        }
        assert_eq!(p.radius, 3);
        assert_eq!(p.faint, alpha(0xf2f1ee, 126));
        assert_eq!(Effects::of(Profile::Clean, hex(0)), Effects::default());
    }

    #[test]
    fn profile_ids_round_trip_and_unknown_is_clean() {
        for p in Profile::ALL {
            assert_eq!(Profile::from_id(p.id()), p);
        }
        assert_eq!(Profile::from_id("neon-pink"), Profile::Clean);
    }

    #[test]
    fn bridge_follows_its_accent() {
        for (_, a) in BRIDGE_ACCENTS {
            let p = Palette::bridge(a);
            assert_eq!(p.accent, a);
            assert_eq!(p.label, a);
            assert_eq!(Effects::of(Profile::Bridge, a).brackets, Some(a));
        }
    }

    /// The overlay keeps its original colours unless overlay effects are on.
    #[test]
    fn overlay_stays_original_unless_asked() {
        let mut look = Look::new(Profile::Hologram, BRIDGE_ACCENTS[0].1);
        set_look(look);
        assert_eq!(overlay_ink(), hex(0xe8edf5));
        look.overlay_themed = true;
        set_look(look);
        assert_eq!(overlay_ink(), hex(0xe2f7ff));
        set_look(Look::default());
    }

    #[test]
    fn motion_switch_changes_nothing_else() {
        set_look(Look::new(Profile::Bridge, BRIDGE_ACCENTS[2].1));
        let before = look();
        set_motion(false);
        assert!(!motion());
        assert_eq!(look().palette, before.palette);
        set_look(Look::default());
    }
}

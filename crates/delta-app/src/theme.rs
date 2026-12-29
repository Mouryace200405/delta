//! Design language of the Zed code editor (One Dark): a charcoal editor canvas,
//! darker chrome, thin panel hairlines, compact corners and one blue accent.
//! The layout and icons stay the same; every surface, border and ink comes from
//! the Zed palette tokens. Tokyo Night and Ayu Dark keep the same roles with
//! their own inks.
//!
//! Every colour, radius, shadow and spacing step lives here; views reference
//! these tokens and never hard-code a colour of their own.
//!
//! The UI face is IBM Plex Sans (buttons, labels, navigation), note text and
//! technical metadata use Iosevka Nerd Font Mono, and Symbols Nerd Font Mono
//! sits behind both, so a Nerd Font glyph draws in any text — the editor, a
//! table cell, a heading, a chat bubble or a card. The two Nerd Font files come
//! from the Nerd Fonts release, and their licences sit next to them in
//! `assets/fonts`.
//!
//! The Iosevka faces are subset to the text and symbol blocks this app draws.
//! The full release is 13 MB a face; cutting the alternates and the scripts
//! this app never shows leaves 2.4 MB a face, icons included, so the note face
//! keeps the Nerd Font glyphs on its own grid and the app ships about 10 MB of
//! type instead of 38 MB.

use egui::{
    Color32, FontData, FontDefinitions, FontFamily, FontId, Rounding, Stroke, TextStyle,
};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;
use delta_core::Priority;
use serde::{Deserialize, Serialize};

/// Theme choices. Zed (One Dark) is the default design language and colors.
/// Tokyo Night and Ayu Dark keep the same roles and contrast ladder.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeId {
    #[default]
    #[serde(alias = "flat")]
    Zed,
    TokyoNight,
    AyuDark,
}

impl ThemeId {
    pub const ALL: [ThemeId; 3] = [ThemeId::Zed, ThemeId::TokyoNight, ThemeId::AyuDark];

    pub fn id(self) -> &'static str {
        match self {
            ThemeId::Zed => "zed",
            ThemeId::TokyoNight => "tokyo-night",
            ThemeId::AyuDark => "ayu-dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeId::Zed => "Zed",
            ThemeId::TokyoNight => "Tokyo Night",
            ThemeId::AyuDark => "Ayu Dark",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            ThemeId::Zed => "Zed One Dark: charcoal canvas, blue accent.",
            ThemeId::TokyoNight => "Deep navy with blue, purple and green inks.",
            ThemeId::AyuDark => "Warm charcoal with Ayu orange and gold inks.",
        }
    }

    fn index(self) -> u8 {
        match self {
            ThemeId::Zed => 0,
            ThemeId::TokyoNight => 1,
            ThemeId::AyuDark => 2,
        }
    }
}

static CURRENT_THEME: AtomicU8 = AtomicU8::new(0);

/// The theme selected in settings.
pub fn current() -> ThemeId {
    match CURRENT_THEME.load(Ordering::Relaxed) {
        1 => ThemeId::TokyoNight,
        2 => ThemeId::AyuDark,
        _ => ThemeId::Zed,
    }
}

pub fn set_theme(theme: ThemeId) {
    CURRENT_THEME.store(theme.index(), Ordering::Relaxed);
}

/// Every color role of one theme. Components never use raw colors; they read
/// these roles through the token functions below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg_app: Color32,
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_field: Color32,
    pub bg_control: Color32,
    pub bg_hover: Color32,
    pub bg_selected: Color32,
    pub bg_elevated: Color32,
    pub bg_floating: Color32,
    pub line_soft: Color32,
    pub line: Color32,
    pub line_strong: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub on_brand: Color32,
    pub accent_muted: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub danger: Color32,
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn palette_of(theme: ThemeId) -> Palette {
    match theme {
        ThemeId::Zed => Palette {
            bg_app: rgb(0x282C34),
            bg_panel: rgb(0x21252B),
            bg_card: rgb(0x2C313A),
            bg_field: rgb(0x1E2227),
            bg_control: rgb(0x2C313A),
            bg_hover: rgb(0x353B45),
            bg_selected: rgb(0x3E4451),
            bg_elevated: rgb(0x2C313A),
            bg_floating: rgb(0x2C313A),
            line_soft: rgb(0x181A1F),
            line: rgb(0x3B4048),
            line_strong: rgb(0x4B5263),
            text: rgb(0xABB2BF),
            text_dim: rgb(0xA6AEBD),
            text_faint: rgb(0x9FA8BA),
            accent: rgb(0x61AFEF),
            accent_text: rgb(0x61AFEF),
            on_brand: rgb(0x1E2227),
            accent_muted: Color32::from_rgba_unmultiplied(97, 175, 239, 42),
            ok: rgb(0x98C379),
            warn: rgb(0xE5C07B),
            danger: rgb(0xE57780),
        },
        ThemeId::TokyoNight => Palette {
            bg_app: rgb(0x1A1B26),
            bg_panel: rgb(0x16161E),
            bg_card: rgb(0x1F2335),
            bg_field: rgb(0x16161E),
            bg_control: rgb(0x24283B),
            bg_hover: rgb(0x292E42),
            bg_selected: rgb(0x2E344B),
            bg_elevated: rgb(0x1F2335),
            bg_floating: rgb(0x24283B),
            line_soft: rgb(0x2A2F45),
            line: rgb(0x3B4261),
            line_strong: rgb(0x4A5378),
            text: rgb(0xC0CAF5),
            text_dim: rgb(0xA9B1D6),
            text_faint: rgb(0x98A1CC),
            accent: rgb(0x7AA2F7),
            accent_text: rgb(0x7DCFFF),
            on_brand: rgb(0x16161E),
            accent_muted: Color32::from_rgba_unmultiplied(122, 162, 247, 38),
            ok: rgb(0x9ECE6A),
            warn: rgb(0xE0AF68),
            danger: rgb(0xF7768E),
        },
        ThemeId::AyuDark => Palette {
            bg_app: rgb(0x0B0E14),
            bg_panel: rgb(0x0D1017),
            bg_card: rgb(0x131721),
            bg_field: rgb(0x0F131C),
            bg_control: rgb(0x151A24),
            bg_hover: rgb(0x1B2230),
            bg_selected: rgb(0x232D3F),
            bg_elevated: rgb(0x171D29),
            bg_floating: rgb(0x1B2230),
            line_soft: rgb(0x1E2636),
            line: rgb(0x2D3648),
            line_strong: rgb(0x3B475C),
            text: rgb(0xBFBDB6),
            text_dim: rgb(0xA6A29B),
            text_faint: rgb(0x8E96A3),
            accent: rgb(0xFF8F40),
            accent_text: rgb(0xFFB454),
            on_brand: rgb(0x0B0E14),
            accent_muted: Color32::from_rgba_unmultiplied(255, 143, 64, 38),
            ok: rgb(0xAAD94C),
            warn: rgb(0xE6B450),
            danger: rgb(0xF26D78),
        },
    }
}

fn palette() -> Palette {
    palette_of(current())
}

// Surfaces — one neutral ink family, layered flat (never bright shadows).
pub fn bg_app() -> Color32 { palette().bg_app }
pub fn bg_panel() -> Color32 { palette().bg_panel }
pub fn bg_card() -> Color32 { palette().bg_card }
pub fn bg_field() -> Color32 { palette().bg_field }
pub fn bg_input() -> Color32 { palette().bg_field }
pub fn bg_control() -> Color32 { palette().bg_control }
pub fn bg_hover() -> Color32 { palette().bg_hover }
pub fn bg_selected() -> Color32 { palette().bg_selected }
pub fn bg_active() -> Color32 { palette().bg_selected }
pub fn bg_elevated() -> Color32 { palette().bg_elevated }
pub fn bg_floating() -> Color32 { palette().bg_floating }

// Strokes.
pub fn line_soft() -> Color32 { palette().line_soft }
pub fn line() -> Color32 { palette().line }
pub fn line_strong() -> Color32 { palette().line_strong }

// Text ladder (all pass 4.5:1 on every surface in every theme).
pub fn text() -> Color32 { palette().text }
pub fn text_dim() -> Color32 { palette().text_dim }
pub fn text_faint() -> Color32 { palette().text_faint }
pub fn text_quiet() -> Color32 { palette().text_faint }
pub fn gutter() -> Color32 { palette().text_faint }

// Accent and status inks.
pub fn accent() -> Color32 { palette().accent }
pub fn accent_text() -> Color32 { palette().accent_text }
pub fn on_brand() -> Color32 { palette().on_brand }
pub fn accent_soft() -> Color32 { palette().accent_text }
pub fn accent_muted() -> Color32 { palette().accent_muted }
pub fn blue() -> Color32 { palette().accent_text }
pub fn warn() -> Color32 { palette().warn }
pub fn danger() -> Color32 { palette().danger }
pub fn ok() -> Color32 { palette().ok }
pub fn selection() -> Color32 { palette().accent_muted }
pub fn math() -> Color32 { palette().accent_text }

/// Radii by role. Distinct steps: chip, control, surface, card, floating,
/// panel, frame, round. Never invent a radius at a call site.
pub fn radius_chip() -> Rounding {
    Rounding::same(3.0)
}
/// `control` — buttons, inputs, keycaps.
pub fn radius_control() -> Rounding {
    Rounding::same(4.0)
}
/// `surface` — chat bubbles and sidebar rows.
pub fn radius_surface() -> Rounding {
    Rounding::same(5.0)
}
/// `card` — cards, tables, banners, menus.
pub fn radius_card() -> Rounding {
    Rounding::same(6.0)
}
/// `floating` — popovers, dialogs, choice tiles, menus.
pub fn radius_floating() -> Rounding {
    Rounding::same(8.0)
}
/// `panel` — outer corners of panels and the stage.
pub fn radius_panel() -> Rounding {
    Rounding::same(8.0)
}
/// `frame` — workspace / large outer card.
pub fn radius_frame() -> Rounding {
    Rounding::same(8.0)
}
/// `round` — switches, swatches, dots and compact pills.
pub fn radius_round() -> Rounding {
    Rounding::same(255.0)
}
// Legacy aliases kept for existing call sites; new code uses the role names.
pub fn radius_sm() -> Rounding {
    radius_control()
}
pub fn radius_md() -> Rounding {
    radius_card()
}
pub fn radius_pill() -> Rounding {
    radius_round()
}

/// `shadow.floating` — only menus, popovers, dialogs and toasts. A soft,
/// downward-weighted drop under a thin hairline; no inline surface casts it.
pub fn floating_shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: egui::vec2(0.0, 4.0),
        blur: 12.0,
        spread: 0.0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
    }
}

/// Spacing scale (4px base grid).
pub const SPACE_XS: f32 = 4.0;
pub const SPACE_SM: f32 = 8.0;
pub const SPACE_MD: f32 = 12.0;
pub const SPACE_LG: f32 = 16.0;

pub const UI_SIZE: f32 = 12.5;
pub const META_SIZE: f32 = 9.5;
/// Default note text size. The live size comes from [`mono_size`], which the
/// editor font size setting changes.
pub const MONO_SIZE: f32 = 13.0;

/// Live editor text size in points; 0 means "not set yet" (use MONO_SIZE).
static MONO_SIZE_SETTING: AtomicU32 = AtomicU32::new(0);
static LINE_NUMBERS: AtomicBool = AtomicBool::new(true);

/// Current note text size in points, set by the editor font size setting.
pub fn mono_size() -> f32 {
    let bits = MONO_SIZE_SETTING.load(Ordering::Relaxed);
    if bits == 0 {
        MONO_SIZE
    } else {
        f32::from_bits(bits)
    }
}

pub fn set_mono_size(size: f32) {
    let size = size.clamp(9.0, 28.0);
    MONO_SIZE_SETTING.store(size.to_bits(), Ordering::Relaxed);
}

/// Draw the line number column in the editor gutter?
pub fn show_line_numbers() -> bool {
    LINE_NUMBERS.load(Ordering::Relaxed)
}

pub fn set_line_numbers(show: bool) {
    LINE_NUMBERS.store(show, Ordering::Relaxed);
}

const DISPLAY: &str = "display";
const BOLD: &str = "bold";
const ITALIC: &str = "italic";

pub fn display_family() -> FontFamily {
    FontFamily::Name(Arc::from(DISPLAY))
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, display_family())
}

/// Bold monospace, so `**strong**` in the editor stays on the character grid.
pub fn bold_family() -> FontFamily {
    FontFamily::Name(Arc::from(BOLD))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

/// Italic monospace for `*emphasis*`, keeping the editor's grid.
pub fn italic_family() -> FontFamily {
    FontFamily::Name(Arc::from(ITALIC))
}

pub fn italic(size: f32) -> FontId {
    FontId::new(size, italic_family())
}

/// A translucent fill of `color`, for quote bands and other tints that must
/// follow the palette instead of a hard-coded hue.
pub fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

pub fn priority_color(priority: Priority) -> Color32 {
    match priority {
        Priority::P1 => danger(),
        Priority::P2 => warn(),
        Priority::P3 => blue(),
    }
}

pub fn event_color(color: delta_core::EventColor) -> Color32 {
    use delta_core::EventColor;
    match color {
        EventColor::Blue => blue(),
        EventColor::Green => ok(),
        EventColor::Amber => warn(),
        EventColor::Rose => danger(),
        EventColor::Violet => math(),
        EventColor::Slate => text_dim(),
    }
}

pub fn event_tint(color: delta_core::EventColor) -> Color32 {
    tint(event_color(color), 46)
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    apply_style(ctx);
}

/// Re-apply the widget style for the current palette without reloading fonts.
pub fn refresh_style(ctx: &egui::Context) {
    apply_style(ctx);
    if crate::ui_mobile::active() {
        apply_compact_style(ctx);
    }
}

fn apply_style(ctx: &egui::Context) {
    // Never show egui's widget-id debug tooltips over the real UI. Both this and
    // `style.debug` below only exist while `debug_assertions` are on, so a
    // release build has to skip them.
    #[cfg(debug_assertions)]
    ctx.set_debug_on_hover(false);

    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();

    visuals.panel_fill = bg_app();
    visuals.window_fill = bg_elevated();
    visuals.extreme_bg_color = bg_field();
    visuals.faint_bg_color = bg_panel();
    visuals.code_bg_color = bg_card();
    visuals.override_text_color = Some(text());
    visuals.hyperlink_color = accent_text();
    // Floating surfaces keep the one soft shadow under a thin hairline; inline
    // surfaces stay flat.
    visuals.window_stroke = Stroke::new(1.0, line_soft());
    visuals.window_rounding = radius_floating();
    visuals.menu_rounding = radius_floating();
    visuals.window_shadow = floating_shadow();
    visuals.popup_shadow = floating_shadow();
    visuals.selection.bg_fill = bg_selected();
    visuals.selection.stroke = Stroke::new(1.0, accent());

    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.rounding = radius_control();
        widget.expansion = 0.0;
    }

    visuals.widgets.noninteractive.bg_fill = bg_panel();
    visuals.widgets.noninteractive.weak_bg_fill = bg_panel();
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line_soft());
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, text());

    // Rest: soft fill, no outline. States are derived from the ink ladder.
    visuals.widgets.inactive.bg_fill = bg_control();
    visuals.widgets.inactive.weak_bg_fill = bg_control();
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, line());
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, text_dim());

    // Hover: next ink step with a thin outline, like a Zed toolbar button.
    visuals.widgets.hovered.bg_fill = bg_hover();
    visuals.widgets.hovered.weak_bg_fill = bg_hover();
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, line_strong());
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, text());

    // Pressed: selected ink step with the blue accent outline.
    visuals.widgets.active.bg_fill = bg_selected();
    visuals.widgets.active.weak_bg_fill = bg_selected();
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, accent());
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, text());

    // Open menus and combo boxes get the panel ink and its hairline.
    visuals.widgets.open.bg_fill = bg_hover();
    visuals.widgets.open.weak_bg_fill = bg_hover();
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, line());
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, text());

    #[cfg(debug_assertions)]
    {
        style.debug.debug_on_hover = false;
    }
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(SPACE_SM, SPACE_XS);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);
    // Quiet motion: hover return only (~120 ms); navigation never animates.
    style.animation_time = 0.12;
    style.spacing.indent = SPACE_LG;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = false;
    style.spacing.menu_margin = egui::Margin::same(SPACE_SM);
    style.text_styles = [
        (TextStyle::Heading, display(15.0)),
        (TextStyle::Body, FontId::new(UI_SIZE, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(11.5, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(10.5, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::monospace(MONO_SIZE)),
    ]
    .into();

    ctx.set_style(style);
}

/// The phone build: the same palette, larger type and a thumb's worth of
/// spacing.
///
/// No zoom factor: a phone screen is already about 400 points wide, and
/// scaling that down to 350 only squeezes layouts built for a narrow column.
/// Growing the type and the spacing instead keeps the full width available and
/// every control comfortably tappable.
pub fn install_compact(ctx: &egui::Context) {
    install_fonts(ctx);
    apply_style(ctx);
    apply_compact_style(ctx);
}

fn apply_compact_style(ctx: &egui::Context) {
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(12.0, 8.0);
        style.spacing.interact_size.y = 38.0;
        style.spacing.scroll.bar_width = 10.0;
        style.spacing.scroll.floating = true;
        style.text_styles.insert(
            TextStyle::Body,
            FontId::new(14.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Button,
            FontId::new(13.0, FontFamily::Proportional),
        );
        style.text_styles.insert(
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        );
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.5));
    });
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "plex-sans".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf")),
    );
    fonts.font_data.insert(
        "plex-sans-semibold".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf")),
    );
    fonts.font_data.insert(
        "iosevka".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/IosevkaNerdFontMono-Regular.ttf")),
    );
    fonts.font_data.insert(
        "iosevka-bold".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/IosevkaNerdFontMono-Bold.ttf")),
    );
    fonts.font_data.insert(
        "iosevka-italic".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/IosevkaNerdFontMono-Italic.ttf")),
    );
    // The icon face for the UI: IBM Plex Sans has no Nerd Font glyphs, so
    // without this an icon in a heading, a card or a chat message draws as a
    // box. It stays out of the note families on purpose: its glyphs are one em
    // wide, which would break the monospace grid a table cell is measured on.
    fonts.font_data.insert(
        "symbols".to_owned(),
        FontData::from_static(include_bytes!(
            "../assets/fonts/SymbolsNerdFontMono-Regular.ttf"
        )),
    );
    // The same face at half size, for the note families. A symbol glyph is one
    // em wide, so half of it is exactly one character cell: the grid survives
    // and a glyph the note face lacks still draws instead of a box.
    fonts.font_data.insert(
        "symbols-cell".to_owned(),
        FontData::from_static(include_bytes!(
            "../assets/fonts/SymbolsNerdFontMono-Regular.ttf"
        ))
        .tweak(egui::FontTweak {
            scale: 0.5,
            ..Default::default()
        }),
    );

    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, "plex-sans".to_owned());
    // Before egui's own fallbacks, after the face that carries the letters.
    proportional.insert(1, "symbols".to_owned());

    // The note faces carry the icons themselves, half a character wide each,
    // so a table cell with an icon still measures like a cell of letters. The
    // half-size symbols face is the last resort for anything they lack.
    let monospace = fonts.families.entry(FontFamily::Monospace).or_default();
    monospace.insert(0, "iosevka".to_owned());
    monospace.insert(1, "symbols-cell".to_owned());

    fonts.families.insert(
        display_family(),
        vec![
            "plex-sans-semibold".to_owned(),
            "plex-sans".to_owned(),
            "symbols".to_owned(),
        ],
    );
    fonts.families.insert(
        bold_family(),
        vec![
            "iosevka-bold".to_owned(),
            "iosevka".to_owned(),
            "symbols-cell".to_owned(),
        ],
    );
    fonts.families.insert(
        italic_family(),
        vec![
            "iosevka-italic".to_owned(),
            "iosevka".to_owned(),
            "symbols-cell".to_owned(),
        ],
    );

    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the atlas puts one glyph, and how big its bitmap is.
    fn bitmap(ctx: &egui::Context, family: &FontFamily, ch: char) -> ([u16; 2], egui::Vec2) {
        ctx.fonts(|fonts| {
            let galley =
                fonts.layout_no_wrap(ch.to_string(), FontId::new(13.0, family.clone()), text());
            let glyph = &galley.rows[0].glyphs[0];
            (glyph.uv_rect.min, glyph.uv_rect.size)
        })
    }

    /// The Smez design-language tokens must stay exactly as specified, so no
    /// view drifts to an ad-hoc colour, radius or shadow.
    #[test]
    fn zed_design_tokens_are_exact() {
        let rgb = |c: Color32| (c.r(), c.g(), c.b());
        assert_eq!(rgb(bg_app()), (0x28, 0x2C, 0x34));
        assert_eq!(rgb(bg_panel()), (0x21, 0x25, 0x2B));
        assert_eq!(rgb(bg_card()), (0x2C, 0x31, 0x3A));
        assert_eq!(rgb(bg_field()), (0x1E, 0x22, 0x27));
        assert_eq!(rgb(bg_control()), (0x2C, 0x31, 0x3A));
        assert_eq!(rgb(bg_elevated()), (0x2C, 0x31, 0x3A));
        assert_eq!(rgb(bg_hover()), (0x35, 0x3B, 0x45));
        assert_eq!(rgb(bg_active()), (0x3E, 0x44, 0x51));
        assert_eq!(rgb(line_soft()), (0x18, 0x1A, 0x1F));
        assert_eq!(rgb(line()), (0x3B, 0x40, 0x48));
        assert_eq!(rgb(text()), (0xAB, 0xB2, 0xBF));
        assert_eq!(rgb(text_dim()), (0xA6, 0xAE, 0xBD));
        assert_eq!(rgb(text_faint()), (0x9F, 0xA8, 0xBA));
        assert_eq!(rgb(accent()), (0x61, 0xAF, 0xEF));
        assert_eq!(rgb(accent_text()), (0x61, 0xAF, 0xEF));
        assert_eq!(accent_muted(), Color32::from_rgba_unmultiplied(97, 175, 239, 42));
        assert_eq!(rgb(ok()), (0x98, 0xC3, 0x79));
        assert_eq!(rgb(warn()), (0xE5, 0xC0, 0x7B));
        assert_eq!(rgb(danger()), (0xE5, 0x77, 0x80));
        assert_eq!((bg_input(), bg_floating()), (bg_field(), Color32::from_rgb(0x2C, 0x31, 0x3A)));
        assert_eq!(selection(), accent_muted());
        // Compact Zed corners by role.
        assert_eq!(radius_chip().nw, 3.0);
        assert_eq!(radius_control().nw, 4.0);
        assert_eq!(radius_surface().nw, 5.0);
        assert_eq!(radius_card().nw, 6.0);
        assert_eq!(radius_floating().nw, 8.0);
        assert_eq!(radius_panel().nw, 8.0);
        assert_eq!(radius_frame().nw, 8.0);
        assert_eq!(radius_round().nw, 255.0);
        assert_eq!((radius_sm(), radius_md(), radius_pill()), (radius_control(), radius_card(), radius_round()));
        // Floating surfaces get a short drop under a hairline; inline frames cast none.
        let shadow = floating_shadow();
        assert_eq!(shadow.offset, egui::vec2(0.0, 4.0));
        assert_eq!(shadow.blur, 12.0);
        assert!(shadow.color.a() > 120 && shadow.color.a() < 160);
    }

    /// Every text ink must clear 4.5:1 on the brightest surface it can sit on,
    /// in every theme.
    #[test]
    fn text_ladder_meets_contrast() {
        fn lum(c: Color32) -> f32 {
            let channel = |v: u8| {
                let s = v as f32 / 255.0;
                if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
        }
        fn ratio(a: Color32, b: Color32) -> f32 {
            let (la, lb) = (lum(a), lum(b));
            (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
        }
        for theme in ThemeId::ALL {
            let p = palette_of(theme);
            for ink in [p.text, p.text_dim, p.text_faint] {
                for surface in [p.bg_app, p.bg_panel, p.bg_card, p.bg_field, p.bg_elevated, p.bg_hover] {
                    assert!(
                        ratio(ink, surface) >= 4.5,
                        "{theme:?}: {ink:?} on {surface:?} is {:.2}:1",
                        ratio(ink, surface)
                    );
                }
            }
            // The accent text ink and status inks stay readable on the canvas too.
            for ink in [p.accent_text, p.ok, p.warn, p.danger] {
                assert!(
                    ratio(ink, p.bg_app) >= 4.5,
                    "{theme:?}: {ink:?} on canvas is {:.2}:1",
                    ratio(ink, p.bg_app)
                );
            }
            assert!(
                ratio(p.on_brand, p.accent) >= 4.5,
                "{theme:?}: on-brand on accent is {:.2}:1",
                ratio(p.on_brand, p.accent)
            );
        }
    }

    #[test]
    fn theme_ids_round_trip() {
        for theme in ThemeId::ALL {
            let json = serde_json::to_string(&theme).unwrap();
            assert_eq!(json.trim_matches('"'), theme.id());
            assert_eq!(serde_json::from_str::<ThemeId>(&json).unwrap(), theme);
        }
        assert_eq!(serde_json::from_str::<ThemeId>("\"flat\"").unwrap(), ThemeId::Zed);
        assert_eq!(serde_json::from_str::<ThemeId>("\"zed\"").unwrap(), ThemeId::Zed);
    }

    #[test]
    fn nerd_glyphs_draw_in_every_family() {
        let ctx = egui::Context::default();
        install(&ctx);
        // Fonts only exist after one frame.
        let _ = ctx.run(Default::default(), |_| {});

        let families = [
            FontFamily::Proportional,
            FontFamily::Monospace,
            display_family(),
            bold_family(),
            italic_family(),
        ];
        // A glyph no face carries falls back to the replacement box; an icon
        // that draws has its own bitmap.
        for family in families {
            let missing = bitmap(&ctx, &family, '\u{25fb}');
            for icon in ['\u{e0b0}', '\u{f015}', '\u{f0001}', '\u{e7b3}', '\u{f0a9b}'] {
                let drawn = bitmap(&ctx, &family, icon);
                assert!(
                    drawn.1.x > 0.0 && drawn != missing,
                    "{family:?} cannot draw U+{:04X}",
                    icon as u32
                );
            }
        }
    }

    #[test]
    fn a_ligature_glyph_is_exactly_its_characters_wide() {
        let ctx = egui::Context::default();
        install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let advance = |sample: &str| {
            ctx.fonts(|fonts| {
                let galley = fonts.layout_no_wrap(
                    sample.to_owned(),
                    FontId::monospace(MONO_SIZE),
                    crate::theme::text(),
                );
                galley.rows[0].glyphs[0].advance_width
            })
        };
        let one = advance(" ");
        let mut checked = 0;
        for (sequence, glyph) in crate::ligatures_data::LIGATURES {
            let got = advance(&glyph.to_string());
            let cells = sequence.chars().count() as f32;
            assert!(
                (got - one * cells).abs() < 0.1,
                "{sequence:?} draws {got} wide, not {cells} cells"
            );
            checked += 1;
        }
        assert!(checked > 30, "the table carries the ligatures");
    }

    #[test]
    fn the_note_face_is_still_monospaced() {
        let ctx = egui::Context::default();
        install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});
        let advance = |ch: char| {
            ctx.fonts(|fonts| {
                let galley = fonts.layout_no_wrap(
                    ch.to_string(),
                    FontId::monospace(MONO_SIZE),
                    text(),
                );
                galley.rows[0].glyphs[0].advance_width
            })
        };
        for ch in ['m', 'i', '0', '`', '|', '#', '\u{f015}', '\u{e0b0}'] {
            assert_eq!(advance(ch), advance(' '), "{ch:?} is off the grid");
        }
    }
}

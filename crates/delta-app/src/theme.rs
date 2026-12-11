//! Ayu Dark theme: near-black blue surfaces, a gold accent, hairline
//! separators, flat widgets.
//!
//! The palette is Ayu Dark (<https://ayutheme.com>, MIT). The UI face is IBM
//! Plex Sans, note text and code use Iosevka Nerd Font Mono, and Symbols Nerd
//! Font Mono sits behind both, so a Nerd Font glyph draws in any text — the
//! editor, a table cell, a heading, a chat bubble or a card. The two Nerd Font
//! files come from the Nerd Fonts release, and their licences sit next to them
//! in `assets/fonts`.
//!
//! The Iosevka faces are subset to the text and symbol blocks this app draws.
//! The full release is 13 MB a face; cutting the alternates and the scripts
//! this app never shows leaves 2.4 MB a face, icons included, so the note face
//! keeps the Nerd Font glyphs on its own grid and the app ships about 10 MB of
//! type instead of 38 MB.

use egui::{
    Color32, FontData, FontDefinitions, FontFamily, FontId, Rounding, Stroke, TextStyle,
};
use std::sync::Arc;
use delta_core::Priority;

// Ayu Dark surfaces, darkest to lightest.
pub const BG_APP: Color32 = Color32::from_rgb(0x0a, 0x0e, 0x14);
pub const BG_PANEL: Color32 = Color32::from_rgb(0x0d, 0x10, 0x17);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x10, 0x14, 0x1c);
pub const BG_CARD: Color32 = Color32::from_rgb(0x14, 0x18, 0x21);
pub const BG_ACTIVE: Color32 = Color32::from_rgb(0x1b, 0x1f, 0x29);

pub const LINE: Color32 = Color32::from_rgb(0x07, 0x09, 0x0d);
pub const LINE_SOFT: Color32 = Color32::from_rgb(0x1b, 0x1f, 0x29);

// Ayu Dark text.
pub const TEXT: Color32 = Color32::from_rgb(0xbf, 0xbd, 0xb6);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8a, 0x89, 0x86);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x5a, 0x66, 0x73);
pub const GUTTER: Color32 = Color32::from_rgb(0x4a, 0x55, 0x63);

// Ayu Dark accents.
pub const ACCENT: Color32 = Color32::from_rgb(0xe6, 0xb4, 0x50); // gold
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x39, 0xba, 0xe6); // cyan
pub const BLUE: Color32 = Color32::from_rgb(0x59, 0xc2, 0xff);
pub const WARN: Color32 = Color32::from_rgb(0xff, 0xb4, 0x54);
pub const DANGER: Color32 = Color32::from_rgb(0xd9, 0x57, 0x57);
pub const OK: Color32 = Color32::from_rgb(0x70, 0xbf, 0x56);
pub const SELECTION: Color32 = Color32::from_rgb(0x21, 0x27, 0x33);
/// Math and code types read in this violet, the way Ayu draws constants.
pub const MATH: Color32 = Color32::from_rgb(0xd2, 0xa6, 0xff);

pub const UI_SIZE: f32 = 12.5;
pub const META_SIZE: f32 = 9.5;
pub const MONO_SIZE: f32 = 13.0;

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
        Priority::P1 => DANGER,
        Priority::P2 => WARN,
        Priority::P3 => BLUE,
    }
}

pub fn event_color(color: delta_core::EventColor) -> Color32 {
    use delta_core::EventColor;
    match color {
        EventColor::Blue => BLUE,
        EventColor::Green => OK,
        EventColor::Amber => WARN,
        EventColor::Rose => DANGER,
        EventColor::Violet => MATH,
        EventColor::Slate => TEXT_DIM,
    }
}

pub fn event_tint(color: delta_core::EventColor) -> Color32 {
    tint(event_color(color), 46)
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);

    // Never show egui's widget-id debug tooltips over the real UI. Both this and
    // `style.debug` below only exist while `debug_assertions` are on, so a
    // release build has to skip them.
    #[cfg(debug_assertions)]
    ctx.set_debug_on_hover(false);

    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();

    visuals.panel_fill = BG_APP;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_INPUT;
    visuals.faint_bg_color = BG_PANEL;
    visuals.override_text_color = Some(TEXT);
    visuals.hyperlink_color = ACCENT;
    visuals.window_stroke = Stroke::new(1.0, LINE);
    visuals.window_rounding = Rounding::ZERO;
    visuals.menu_rounding = Rounding::ZERO;
    visuals.selection.bg_fill = SELECTION;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);

    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.rounding = Rounding::ZERO;
    }

    visuals.widgets.noninteractive.bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE_SOFT);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);

    visuals.widgets.inactive.bg_fill = BG_CARD;
    visuals.widgets.inactive.weak_bg_fill = BG_CARD;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, LINE_SOFT);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_DIM);

    visuals.widgets.hovered.bg_fill = BG_ACTIVE;
    visuals.widgets.hovered.weak_bg_fill = BG_ACTIVE;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, LINE_SOFT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);

    visuals.widgets.active.bg_fill = SELECTION;
    visuals.widgets.active.weak_bg_fill = SELECTION;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);

    #[cfg(debug_assertions)]
    {
        style.debug.debug_on_hover = false;
    }
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 3.0);
    style.spacing.indent = 14.0;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = false;
    style.spacing.menu_margin = egui::Margin::same(6.0);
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
    install(ctx);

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
                fonts.layout_no_wrap(ch.to_string(), FontId::new(13.0, family.clone()), TEXT);
            let glyph = &galley.rows[0].glyphs[0];
            (glyph.uv_rect.min, glyph.uv_rect.size)
        })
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
        let advance = |text: &str| {
            ctx.fonts(|fonts| {
                let galley = fonts.layout_no_wrap(
                    text.to_owned(),
                    FontId::monospace(MONO_SIZE),
                    TEXT,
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
                    TEXT,
                );
                galley.rows[0].glyphs[0].advance_width
            })
        };
        for ch in ['m', 'i', '0', '`', '|', '#', '\u{f015}', '\u{e0b0}'] {
            assert_eq!(advance(ch), advance(' '), "{ch:?} is off the grid");
        }
    }
}

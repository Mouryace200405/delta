//! Small shared widgets so every panel uses the same type scale, colours,
//! radii and spacing from the flat design tokens in `theme.rs`.
//!
//! Flat, not boxed: sections are grouped with whitespace, not nested cards.
//! Controls use `radius_control`; floating surfaces are the only ones with a
//! shadow. Style lives here, never at the call site.
//!
//! Icons are painted as vectors instead of glyphs: the bundled Plex/Lilex fonts
//! have no symbol coverage, and font fallback made the old glyph buttons
//! invisible on some systems.

use crate::theme;
use egui::{Color32, Response, RichText, Rounding, Sense, Stroke};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Plus,
    Close,
    Home,
    Circle,
    Check,
    Clock,
    Folder,
    FolderPlus,
    Note,
    Calendar,
    Chat,
    Graph,
    Settings,
    ChevronDown,
    ChevronUp,
    Panel,
    Search,
    /// Read aloud: the desktop has a local voice, the phone does not.
    #[cfg(not(target_os = "android"))]
    Speaker,
    Split,
}

/// Tiny uppercase section label (`EXPLORER`, `MORNING`, …).
pub fn section(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(9.5)
            .color(theme::text_faint()),
    );
}

/// Monospace secondary text: paths, counts, shortcuts.
pub fn meta(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(
        RichText::new(text.into())
            .size(theme::META_SIZE)
            .monospace()
            .color(theme::text_faint()),
    );
}

/// Primary title line, semibold Plex.
pub fn title(ui: &mut egui::Ui, text: impl Into<String>, size: f32) {
    ui.label(
        RichText::new(text.into())
            .size(size)
            .family(theme::display_family())
            .color(theme::text()),
    );
}

/// A 1px separator that spans the available width.
pub fn hairline(ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, Rounding::ZERO, theme::line_soft());
}

/// Small coloured dot for the status bar.
pub fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.0, color);
}

/// Non-interactive painted icon, 14×14, for list bullets and status marks.
pub fn icon(ui: &mut egui::Ui, icon: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
    draw_icon(ui.painter(), rect, icon, color);
}

/// The one remove affordance used by every list row and tab: a 20×20 painted
/// cross at the row's trailing edge, with the same hover fill everywhere.
/// Close and dismiss icons never carry a tooltip; the cross states the action.
pub fn remove_button(ui: &mut egui::Ui, _tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_control(), theme::bg_hover());
    }
    draw_icon(
        ui.painter(),
        rect,
        Icon::Close,
        if response.hovered() {
            theme::text()
        } else {
            theme::text_faint()
        },
    );
    response
}

/// Borderless painted icon button, 18×18 with a hover fill.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str) -> Response {
    icon_button_tinted(ui, icon, tooltip, theme::text_faint(), theme::text())
}

/// Icon button with explicit colours, e.g. accent when a state is on.
pub fn icon_button_tinted(
    ui: &mut egui::Ui,
    icon: Icon,
    tooltip: &str,
    idle: Color32,
    hot: Color32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_sm(), theme::bg_hover());
    }
    draw_icon(
        ui.painter(),
        rect,
        icon,
        if response.hovered() { hot } else { idle },
    );
    response.on_hover_text(tooltip)
}

/// Flat text button: dim when inactive, full text colour when active.
pub fn text_button(ui: &mut egui::Ui, label: &str, active: bool) -> Response {
    let label =
        RichText::new(label)
            .size(11.0)
            .color(if active { theme::text() } else { theme::text_dim() });
    ui.add(egui::Button::new(label).frame(false))
}

/// A flat, collapsible group for the settings page: whitespace and a quiet
/// sans label in front of the controls, never a box around them.
pub fn group(ui: &mut egui::Ui, title: &str, open: bool, add: impl FnOnce(&mut egui::Ui)) {
    egui::CollapsingHeader::new(
        RichText::new(title.to_uppercase())
            .size(9.5)
            .color(theme::text_faint()),
    )
    .id_salt(title)
    .default_open(open)
    .show(ui, |ui| {
        ui.add_space(2.0);
        add(ui);
        ui.add_space(6.0);
    });
}

/// One label/value row plus a control that spans the panel width.
pub fn slider_row(ui: &mut egui::Ui, label: &str, value: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(10.0).color(theme::text_dim()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .size(9.5)
                    .monospace()
                    .color(theme::text_faint()),
            );
        });
    });
    ui.spacing_mut().slider_width = (ui.available_width() - 6.0).max(60.0);
    add(ui);
    ui.add_space(3.0);
}

/// Flat group: whitespace, not a box. No fill, no outline, no nested card.
pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(theme::SPACE_SM);
}

/// Primary button: the one brand fill, on-brand text, control radius. Style
/// stays in the primitive; call sites pass only the label.
pub fn primary_button(ui: &mut egui::Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(theme::on_brand()))
            .fill(theme::accent())
            .stroke(Stroke::NONE)
            .rounding(theme::radius_control()),
    )
}

/// Destructive button: danger ink on the soft control fill.
pub fn danger_button(ui: &mut egui::Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(theme::danger()))
            .fill(theme::bg_control())
            .stroke(Stroke::NONE)
            .rounding(theme::radius_control()),
    )
}

/// Borderless ghost button for low-emphasis actions.
pub fn ghost_button(ui: &mut egui::Ui, label: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(theme::text_dim())).frame(false),
    )
}

/// A quiet empty state: one line of text, no illustration.
pub fn empty(ui: &mut egui::Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(text).size(10.5).color(theme::text_faint()));
}

/// Small status badge: soft fill, no outline, chip radius. Status colour stays
/// in the label; the fill stays neutral.
pub fn tag(ui: &mut egui::Ui, label: &str, color: Color32) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(9.5).color(color))
            .fill(theme::bg_control())
            .stroke(Stroke::NONE)
            .rounding(theme::radius_chip()),
    )
}

/// Compact key hint, e.g. `⌘S`.
pub fn shortcut(ui: &mut egui::Ui, keys: &str) {
    ui.label(
        RichText::new(keys)
            .size(9.0)
            .monospace()
            .color(theme::text_faint()),
    );
}

/// Paint an icon into an existing rect. Public so custom rows (the file tree)
/// can draw the same glyphs as the shared buttons.
pub fn draw_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.5;
    let stroke = Stroke::new(1.2, color);
    let point = |dx: f32, dy: f32| egui::pos2(center.x + dx, center.y + dy);

    match icon {
        Icon::Search => {
            let lens = point(-radius * 0.18, -radius * 0.18);
            painter.circle_stroke(lens, radius * 0.5, stroke);
            painter.line_segment(
                [point(radius * 0.18, radius * 0.18), point(radius * 0.62, radius * 0.62)],
                stroke,
            );
        }
        #[cfg(not(target_os = "android"))]
        Icon::Speaker => {
            // A small cone and two waves: the shape reads as sound at 12 px.
            painter.add(egui::Shape::line(
                vec![
                    point(-radius * 0.58, -radius * 0.2),
                    point(-radius * 0.3, -radius * 0.2),
                    point(-radius * 0.04, -radius * 0.5),
                    point(-radius * 0.04, radius * 0.5),
                    point(-radius * 0.3, radius * 0.2),
                    point(-radius * 0.58, radius * 0.2),
                    point(-radius * 0.58, -radius * 0.2),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    point(radius * 0.18, -radius * 0.26),
                    point(radius * 0.4, 0.0),
                    point(radius * 0.18, radius * 0.26),
                ],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![
                    point(radius * 0.34, -radius * 0.52),
                    point(radius * 0.62, 0.0),
                    point(radius * 0.34, radius * 0.52),
                ],
                stroke,
            ));
        }
        Icon::Split => {
            let frame = egui::Rect::from_center_size(
                center,
                egui::vec2(radius * 1.4, radius * 1.06),
            );
            painter.rect_stroke(frame, Rounding::same(2.0), stroke);
            let x = frame.center().x;
            painter.line_segment(
                [egui::pos2(x, frame.top()), egui::pos2(x, frame.bottom())],
                stroke,
            );
        }
        Icon::Panel => {
            let frame = egui::Rect::from_center_size(
                center,
                egui::vec2(radius * 1.3, radius * 1.06),
            );
            painter.rect_stroke(frame, Rounding::same(2.0), stroke);
            let x = frame.left() + frame.width() * 0.36;
            painter.line_segment(
                [
                    egui::pos2(x, frame.top()),
                    egui::pos2(x, frame.bottom()),
                ],
                stroke,
            );
        }
        Icon::Plus => {
            painter.line_segment(
                [point(-radius * 0.55, 0.0), point(radius * 0.55, 0.0)],
                stroke,
            );
            painter.line_segment(
                [point(0.0, -radius * 0.55), point(0.0, radius * 0.55)],
                stroke,
            );
        }
        Icon::Close => {
            let d = radius * 0.42;
            painter.line_segment([point(-d, -d), point(d, d)], stroke);
            painter.line_segment([point(-d, d), point(d, -d)], stroke);
        }
        Icon::Home => {
            painter.add(egui::Shape::line(
                vec![
                    point(-radius * 0.68, radius * 0.04),
                    point(0.0, -radius * 0.62),
                    point(radius * 0.68, radius * 0.04),
                ],
                stroke,
            ));
            painter.rect_stroke(
                egui::Rect::from_min_max(
                    point(-radius * 0.44, radius * 0.02),
                    point(radius * 0.44, radius * 0.6),
                ),
                Rounding::ZERO,
                stroke,
            );
        }
        Icon::Circle => {
            painter.circle_stroke(center, radius * 0.52, stroke);
        }
        Icon::Check => {
            painter.line_segment(
                [
                    point(-radius * 0.5, 0.0),
                    point(-radius * 0.12, radius * 0.38),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    point(-radius * 0.12, radius * 0.38),
                    point(radius * 0.55, -radius * 0.4),
                ],
                stroke,
            );
        }
        Icon::Clock => {
            painter.circle_stroke(center, radius * 0.55, stroke);
            painter.line_segment([center, point(0.0, -radius * 0.3)], stroke);
            painter.line_segment([center, point(radius * 0.22, 0.0)], stroke);
        }
        Icon::Folder => {
            let w = radius * 1.24;
            let h = radius * 0.94;
            let dx = radius * 0.28;
            painter.add(egui::Shape::line(
                vec![
                    point(-w * 0.5, -h * 0.5 + dx),
                    point(-w * 0.5 + dx * 0.9, -h * 0.5),
                    point(-w * 0.5 + dx * 1.9, -h * 0.5),
                    point(-w * 0.5 + dx * 2.4, -h * 0.5 + dx * 0.9),
                    point(w * 0.5, -h * 0.5 + dx * 0.9),
                    point(w * 0.5, h * 0.5),
                    point(-w * 0.5, h * 0.5),
                    point(-w * 0.5, -h * 0.5 + dx),
                ],
                stroke,
            ));
        }
        Icon::FolderPlus => {
            let w = radius * 1.24;
            let h = radius * 0.94;
            let dx = radius * 0.28;
            painter.add(egui::Shape::line(
                vec![
                    point(-w * 0.5, -h * 0.5 + dx),
                    point(-w * 0.5 + dx * 0.9, -h * 0.5),
                    point(-w * 0.5 + dx * 1.9, -h * 0.5),
                    point(-w * 0.5 + dx * 2.4, -h * 0.5 + dx * 0.9),
                    point(w * 0.5, -h * 0.5 + dx * 0.9),
                    point(w * 0.5, h * 0.5),
                    point(-w * 0.5, h * 0.5),
                    point(-w * 0.5, -h * 0.5 + dx),
                ],
                stroke,
            ));
            let d = radius * 0.26;
            painter.line_segment([point(-d, radius * 0.2), point(d, radius * 0.2)], stroke);
            painter.line_segment(
                [point(0.0, radius * 0.2 - d), point(0.0, radius * 0.2 + d)],
                stroke,
            );
        }
        Icon::Note => {
            let w = radius * 0.86;
            let h = radius * 1.12;
            painter.rect_stroke(
                egui::Rect::from_center_size(center, egui::vec2(w, h)),
                Rounding::same(1.0),
                stroke,
            );
            for i in 0..3 {
                let y = point(0.0, -h * 0.22 + i as f32 * h * 0.22).y;
                painter.line_segment(
                    [
                        egui::pos2(center.x - w * 0.28, y),
                        egui::pos2(center.x + w * 0.28, y),
                    ],
                    Stroke::new(1.0, color),
                );
            }
        }
        Icon::Chat => {
            let w = radius * 1.34;
            let h = radius * 1.02;
            let rect = egui::Rect::from_center_size(
                center - egui::vec2(0.0, radius * 0.12),
                egui::vec2(w, h),
            );
            painter.rect_stroke(rect, Rounding::same(2.0), stroke);
            let tail_x = center.x - w * 0.16;
            painter.add(egui::Shape::line(
                vec![
                    egui::pos2(tail_x, rect.bottom() - 0.5),
                    egui::pos2(tail_x + radius * 0.16, rect.bottom() + radius * 0.28),
                    egui::pos2(tail_x + radius * 0.4, rect.bottom() - 0.5),
                ],
                stroke,
            ));
            for dx in [-w * 0.24, 0.0, w * 0.24] {
                painter.circle_filled(
                    egui::pos2(center.x + dx, rect.center().y - radius * 0.12),
                    1.0,
                    color,
                );
            }
        }
        Icon::Graph => {
            let a = point(-radius * 0.62, radius * 0.46);
            let b = point(0.0, -radius * 0.58);
            let c = point(radius * 0.62, radius * 0.22);
            let thin = Stroke::new(1.0, color);
            painter.line_segment([a, b], thin);
            painter.line_segment([b, c], thin);
            painter.line_segment([a, c], thin);
            for dot in [a, b, c] {
                painter.circle_filled(dot, 1.8, color);
            }
        }
        Icon::Settings => {
            painter.circle_stroke(center, radius * 0.34, stroke);
            for spoke in 0..8 {
                let angle = spoke as f32 * std::f32::consts::TAU / 8.0;
                painter.line_segment(
                    [
                        point(angle.cos() * radius * 0.52, angle.sin() * radius * 0.52),
                        point(angle.cos() * radius * 0.8, angle.sin() * radius * 0.8),
                    ],
                    Stroke::new(1.0, color),
                );
            }
        }
        Icon::ChevronDown => {
            painter.add(egui::Shape::line(
                vec![
                    point(-radius * 0.5, -radius * 0.18),
                    point(0.0, radius * 0.3),
                    point(radius * 0.5, -radius * 0.18),
                ],
                stroke,
            ));
        }
        Icon::ChevronUp => {
            painter.add(egui::Shape::line(
                vec![
                    point(-radius * 0.5, radius * 0.18),
                    point(0.0, -radius * 0.3),
                    point(radius * 0.5, radius * 0.18),
                ],
                stroke,
            ));
        }
        Icon::Calendar => {
            let w = radius * 1.16;
            let h = radius * 1.02;
            let rect = egui::Rect::from_center_size(center, egui::vec2(w, h));
            painter.rect_stroke(rect, Rounding::same(1.0), stroke);
            painter.line_segment(
                [
                    egui::pos2(rect.left(), rect.top() + h * 0.3),
                    egui::pos2(rect.right(), rect.top() + h * 0.3),
                ],
                Stroke::new(1.0, color),
            );
            for dx in [-w * 0.24, w * 0.24] {
                painter.line_segment(
                    [
                        egui::pos2(center.x + dx, rect.top() - 1.0),
                        egui::pos2(center.x + dx, rect.top() + 2.0),
                    ],
                    stroke,
                );
            }
            painter.circle_filled(
                egui::pos2(center.x - w * 0.24, center.y + h * 0.14),
                1.1,
                color,
            );
            painter.circle_filled(
                egui::pos2(center.x + w * 0.24, center.y + h * 0.14),
                1.1,
                color,
            );
        }
    }
}

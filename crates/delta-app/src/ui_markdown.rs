//! Lightweight markdown renderer for chat replies.
//!
//! Streamed model output is markdown, so it is rendered instead of dumped as
//! plain text: headings, paragraphs, bullet/ordered/task lists, quotes, rules,
//! fenced code, inline bold/italic/strike/code and links. It is display-only —
//! the raw markdown is never modified.

use crate::{theme, ui_image, ui_kit};
use egui::{
    Align, Color32, FontId, Label, Layout, RichText, Rounding, Sense, Stroke, TextWrapMode,
    Vec2,
};
use std::path::Path;

pub fn show(ui: &mut egui::Ui, text: &str, base: Option<&Path>) {
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    let mut index = 0usize;
    let mut counter = 0usize;

    while index < lines.len() {
        let raw = lines[index];
        let trimmed = raw.trim_start();
        if trimmed.trim().is_empty() {
            index += 1;
            continue;
        }

        if trimmed.starts_with("```") {
            let language = trimmed.trim_start_matches('`').trim().to_string();
            let mut code: Vec<&str> = Vec::new();
            index += 1;
            while index < lines.len() && !lines[index].trim_start().starts_with("```") {
                code.push(lines[index]);
                index += 1;
            }
            if index < lines.len() {
                index += 1;
            }
            fence_block(ui, &code.join("\n"), &language, counter);
            counter += 1;
            ui.add_space(6.0);
            continue;
        }

        if let Some((alt, target)) = image_line(trimmed) {
            let shown = ui_image::resolve(base, target)
                .is_some_and(|path| ui_image::show(ui, &path, ui.available_width().min(680.0)));
            if !shown {
                let label = if alt.is_empty() { target } else { alt };
                ui.add(
                    Label::new(
                        RichText::new(label)
                            .size(10.5)
                            .italics()
                            .color(theme::text_faint()),
                    )
                    .wrap(),
                );
            }
            index += 1;
            ui.add_space(6.0);
            continue;
        }

        if let Some((level, rest)) = heading(trimmed) {
            heading_block(ui, level, rest);
            index += 1;
            continue;
        }

        if is_rule(trimmed) {
            rule(ui);
            index += 1;
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quoted: Vec<&str> = Vec::new();
            while index < lines.len() && lines[index].trim_start().starts_with('>') {
                quoted.push(
                    lines[index]
                        .trim_start()
                        .trim_start_matches('>')
                        .trim_start(),
                );
                index += 1;
            }
            quote_block(ui, &quoted.join(" "));
            ui.add_space(6.0);
            continue;
        }

        if let Some((rows, next)) = table(&lines, index) {
            table_block(ui, &rows, counter);
            counter += 1;
            index = next;
            ui.add_space(6.0);
            continue;
        }

        if let Some((indent, item)) = list_item(trimmed) {
            list_row(ui, indent, item, counter);
            counter += 1;
            index += 1;
            continue;
        }

        let mut paragraph = vec![trimmed];
        index += 1;
        while index < lines.len() {
            let next = lines[index].trim_start();
            if next.is_empty() || starts_block(next) {
                break;
            }
            paragraph.push(next);
            index += 1;
        }
        inline(ui, &paragraph.join(" "), InlineStyle::body(theme::text()));
        ui.add_space(6.0);
    }
}

fn heading_block(ui: &mut egui::Ui, level: usize, text: &str) {
    let size = match level {
        1 => 14.5,
        2 => 13.2,
        3 => 12.4,
        _ => 11.8,
    };
    let style = InlineStyle {
        heading: true,
        ..InlineStyle::body(theme::text())
    }
    .size(size);
    ui.add_space(if level <= 2 { 4.0 } else { 2.0 });
    inline(ui, text, style);
    ui.add_space(3.0);
}

fn rule(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui_kit::hairline(ui);
    ui.add_space(4.0);
}

fn quote_block(ui: &mut egui::Ui, text: &str) {
    // Quotes use a neutral ink step; accent is never decoration.
    let frame = egui::Frame::none()
        .fill(theme::bg_card())
        .rounding(theme::radius_control())
        .inner_margin(egui::Margin {
            left: 11.0,
            right: 8.0,
            top: 5.0,
            bottom: 5.0,
        })
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 20.0).max(40.0));
            inline(
                ui,
                text,
                InlineStyle {
                    color: theme::text_dim(),
                    ..InlineStyle::body(theme::text())
                },
            );
        });
    let rect = frame.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())),
        theme::radius_chip(),
        theme::line_strong(),
    );
}

fn code_block(ui: &mut egui::Ui, code: &str, language: &str, counter: usize) {
    egui::Frame::none()
        .fill(theme::bg_card())
        .stroke(Stroke::NONE)
        .rounding(theme::radius_card())
        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if !language.is_empty() {
                    ui.label(
                        RichText::new(language)
                            .size(9.0)
                            .monospace()
                            .color(theme::text_faint()),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let id = egui::Id::new(("chat-code", counter));
                    let copied_at: Option<f64> = ui.data(|data| data.get_temp(id));
                    let now = ui.input(|input| input.time);
                    let label = if copied_at.is_some_and(|at| now - at < 1.5) {
                        "copied"
                    } else {
                        "copy"
                    };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(label)
                                    .size(9.0)
                                    .monospace()
                                    .color(theme::text_faint()),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        ui.output_mut(|output| output.copied_text = code.to_string());
                        ui.data_mut(|data| data.insert_temp(id, now));
                    }
                });
            });
            egui::ScrollArea::horizontal()
                .id_salt(("chat-code-scroll", counter))
                .max_height(320.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(code)
                                .size(10.5)
                                .monospace()
                                .color(theme::text_dim()),
                        )
                        .wrap_mode(TextWrapMode::Extend),
                    );
                });
        });
}

/// A fence is code — unless it carries a picture we can draw. `svg` and
/// `mermaid` blocks are rendered, with a `code` toggle for the source.
fn fence_block(ui: &mut egui::Ui, code: &str, language: &str, counter: usize) {
    let Some(kind) = diagram(language, code) else {
        code_block(ui, code, language, counter);
        return;
    };
    let is_svg = matches!(kind, BlockKind::Svg(_));

    let id = egui::Id::new(("fence-source", counter));
    let mut show_source: bool = ui.data(|data| data.get_temp(id)).unwrap_or(false);

    egui::Frame::none()
        .fill(theme::bg_card())
        .stroke(Stroke::NONE)
        .rounding(theme::radius_card())
        .inner_margin(egui::Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(language)
                        .size(9.0)
                        .monospace()
                        .color(theme::text_faint()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if show_source { "preview" } else { "code" };
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(label)
                                    .size(9.0)
                                    .monospace()
                                    .color(theme::text_faint()),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        show_source = !show_source;
                        ui.data_mut(|data| data.insert_temp(id, show_source));
                    }
                });
            });

            let rendered = if show_source {
                false
            } else if is_svg {
                ui_image::show_svg(ui, code, ui.available_width())
            } else {
                crate::mermaid::show(ui, code)
            };

            if !rendered {
                egui::ScrollArea::horizontal()
                    .id_salt(("fence-code", counter))
                    .max_height(320.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(code)
                                    .size(10.5)
                                    .monospace()
                                    .color(theme::text_dim()),
                            )
                            .wrap_mode(TextWrapMode::Extend),
                        );
                    });
            }
        });
}

/// A piece of the text that is drawn rather than read, with the buffer lines it
/// occupies (`first..=last`, 0-based).
pub struct Block {
    pub first: usize,
    pub last: usize,
    pub kind: BlockKind,
}

pub enum BlockKind {
    Svg(String),
    Mermaid(String),
    Image(String),
    /// `$$ … $$` runs and `math` fences: drawn as one converted formula.
    Math(String),
}

/// Fenced diagrams and picture lines, in document order.
pub fn blocks(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let trimmed = lines[index].trim_start();
        if let Some(language) = trimmed.strip_prefix("```") {
            let language = language.trim();
            let start = index;
            index += 1;
            let mut code: Vec<&str> = Vec::new();
            while index < lines.len() && !lines[index].trim_start().starts_with("```") {
                code.push(lines[index]);
                index += 1;
            }
            let last = index.min(lines.len().saturating_sub(1));
            index += 1;
            if let Some(kind) = diagram(language, &code.join("\n")) {
                out.push(Block {
                    first: start,
                    last,
                    kind,
                });
            }
            continue;
        }
        if trimmed.starts_with("$$") {
            // `$$ … $$` on its own lines is one formula, drawn as a block.
            let first = index;
            let opening = trimmed.trim_start_matches("$$");
            if let Some(body) = opening.strip_suffix("$$") {
                if !body.trim().is_empty() {
                    out.push(Block {
                        first,
                        last: first,
                        kind: BlockKind::Math(body.trim().to_string()),
                    });
                    index += 1;
                    continue;
                }
            }
            index += 1;
            let mut body: Vec<String> = Vec::new();
            if !opening.trim().is_empty() {
                body.push(opening.to_string());
            }
            while index < lines.len() && !lines[index].trim_end().ends_with("$$") {
                body.push(lines[index].to_string());
                index += 1;
            }
            if index < lines.len() {
                let closing = lines[index].trim_end().trim_end_matches("$$");
                if !closing.trim().is_empty() {
                    body.push(closing.to_string());
                }
                out.push(Block {
                    first,
                    last: index,
                    kind: BlockKind::Math(body.join("\n")),
                });
                index += 1;
            }
            continue;
        }
        if let Some((_, target)) = image_line(trimmed) {
            out.push(Block {
                first: index,
                last: index,
                kind: BlockKind::Image(target.to_string()),
            });
        }
        index += 1;
    }
    out
}
/// `svg` / `mermaid` fences, including fences that hold one without saying so.
pub fn diagram(language: &str, code: &str) -> Option<BlockKind> {
    let declared = language.trim().to_ascii_lowercase();
    if declared == "svg" {
        return Some(BlockKind::Svg(code.to_string()));
    }
    if declared == "mermaid" || declared == "mmd" {
        return Some(BlockKind::Mermaid(code.to_string()));
    }
    if declared == "math" || declared == "latex" || declared == "tex" {
        return Some(BlockKind::Math(code.to_string()));
    }
    let body = code.trim_start();
    if body.starts_with("<svg") || (body.starts_with("<?xml") && body.contains("<svg")) {
        return Some(BlockKind::Svg(code.to_string()));
    }
    if body.starts_with("graph ")
        || body.starts_with("graph\n")
        || body.starts_with("flowchart ")
    {
        return Some(BlockKind::Mermaid(code.to_string()));
    }
    None
}

/// `![alt](path)` occupying a whole line, which is how a picture is written.
fn image_line(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("![")?;
    let close = rest.find("](")?;
    let alt = &rest[..close];
    let tail = &rest[close + 2..];
    if !tail.ends_with(')') {
        return None;
    }
    let target = tail[..tail.len() - 1].trim();
    (!target.is_empty()).then_some((alt, target))
}

fn table_block(ui: &mut egui::Ui, rows: &[Vec<String>], _counter: usize) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return;
    }
    let spacing = 12.0;
    let width = ui.available_width();
    let cell_width =
        ((width - spacing * (columns.saturating_sub(1)) as f32) / columns as f32).max(24.0);

    for (row_index, row) in rows.iter().enumerate() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = spacing;
            for column in 0..columns {
                ui.allocate_ui_with_layout(
                    Vec2::new(cell_width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(cell_width);
                        let cell = row.get(column).map(String::as_str).unwrap_or("");
                        if row_index == 0 {
                            inline(
                                ui,
                                cell,
                                InlineStyle {
                                    heading: true,
                                    ..InlineStyle::body(theme::text())
                                }
                                .size(11.0),
                            );
                        } else {
                            inline(ui, cell, InlineStyle::body(theme::text()));
                        }
                    },
                );
            }
        });
        if row_index == 0 {
            ui_kit::hairline(ui);
            ui.add_space(3.0);
        } else {
            ui.add_space(3.0);
        }
    }
}

fn list_row(ui: &mut egui::Ui, indent: usize, item: ListItem<'_>, _counter: usize) {
    let inset = indent.min(4) as f32 * 12.0;
    ui.horizontal_top(|ui| {
        ui.add_space(inset);
        match item {
            ListItem::Bullet(text) => {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 16.0), Sense::hover());
                ui.painter().circle_filled(
                    egui::pos2(rect.center().x, rect.center().y + 1.0),
                    2.0,
                    theme::text_dim(),
                );
                ui.add_space(4.0);
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    Vec2::new(width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(width);
                        inline(ui, text, InlineStyle::body(theme::text()));
                    },
                );
            }
            ListItem::Ordered(number, text) => {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(22.0, 16.0), Sense::hover());
                ui.painter().text(
                    rect.right_center() - Vec2::new(2.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    format!("{number}."),
                    FontId::monospace(10.5),
                    theme::text_dim(),
                );
                ui.add_space(4.0);
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    Vec2::new(width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(width);
                        inline(ui, text, InlineStyle::body(theme::text()));
                    },
                );
            }
            ListItem::Task(done, text) => {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(14.0, 16.0), Sense::hover());
                let box_rect = egui::Rect::from_center_size(
                    egui::pos2(rect.center().x - 1.0, rect.center().y),
                    Vec2::new(10.0, 10.0),
                );
                // Checked box is the one accent fill; unchecked is a quiet field.
                let (fill, stroke, tick_color) = if done {
                    (theme::accent(), Stroke::NONE, theme::on_brand())
                } else {
                    (theme::bg_field(), Stroke::new(1.0, theme::line()), theme::text_dim())
                };
                ui.painter()
                    .rect_filled(box_rect, theme::radius_chip(), fill);
                if !done {
                    ui.painter().rect_stroke(
                        box_rect,
                        theme::radius_chip(),
                        stroke,
                    );
                }
                if done {
                    let tick = Stroke::new(1.2, tick_color);
                    ui.painter().line_segment(
                        [
                            egui::pos2(box_rect.left() + 2.0, box_rect.center().y),
                            egui::pos2(box_rect.left() + 4.0, box_rect.bottom() - 2.5),
                        ],
                        tick,
                    );
                    ui.painter().line_segment(
                        [
                            egui::pos2(box_rect.left() + 4.0, box_rect.bottom() - 2.5),
                            egui::pos2(box_rect.right() - 2.0, box_rect.top() + 2.5),
                        ],
                        tick,
                    );
                }
                ui.add_space(4.0);
                let width = ui.available_width();
                let style = InlineStyle {
                    color: if done {
                        theme::text_faint()
                    } else {
                        theme::text()
                    },
                    strike: done,
                    ..InlineStyle::body(theme::text())
                };
                ui.allocate_ui_with_layout(
                    Vec2::new(width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(width);
                        inline(ui, text, style);
                    },
                );
            }
        }
    });
    ui.add_space(2.0);
}

#[derive(Clone, Copy)]
struct InlineStyle {
    size: f32,
    color: Color32,
    heading: bool,
    strike: bool,
}

impl InlineStyle {
    fn body(color: Color32) -> Self {
        Self {
            size: 11.5,
            color,
            heading: false,
            strike: false,
        }
    }

    fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

fn inline(ui: &mut egui::Ui, text: &str, style: InlineStyle) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for span in parse_inline(text) {
            match span {
                Span::Text(text) => {
                    push_label(ui, text, style, false, false);
                }
                Span::Bold(text) => {
                    push_label(ui, text, style, true, false);
                }
                Span::Italic(text) => {
                    push_label(ui, text, style, false, true);
                }
                Span::Strike(text) => {
                    let rich = RichText::new(text)
                        .size(style.size)
                        .color(style.color)
                        .strikethrough();
                    ui.add(Label::new(rich).wrap());
                }
                Span::Code(text) => {
                    let rich = RichText::new(text)
                        .monospace()
                        .size((style.size - 1.2).max(8.0))
                        .color(theme::accent_soft())
                        .background_color(theme::bg_app());
                    ui.add(Label::new(rich).wrap());
                }
                Span::Link(label, url) => {
                    if is_web_url(&url) {
                        let rich = RichText::new(label)
                            .size(style.size)
                            .color(theme::accent_text())
                            .underline();
                        ui.add(egui::Hyperlink::from_label_and_url(rich, url));
                    } else {
                        push_label(ui, label, style, false, false);
                    }
                }
            }
        }
    });
}

fn push_label(ui: &mut egui::Ui, text: &str, style: InlineStyle, bold: bool, italic: bool) {
    let mut rich = RichText::new(text).size(style.size).color(style.color);
    if bold || style.heading {
        rich = rich.family(theme::display_family());
    }
    if italic {
        rich = rich.italics();
    }
    if style.strike {
        rich = rich.strikethrough();
    }
    ui.add(Label::new(rich).wrap());
}

enum Span<'a> {
    Text(&'a str),
    Bold(&'a str),
    Italic(&'a str),
    Strike(&'a str),
    Code(&'a str),
    Link(&'a str, String),
}

fn parse_inline(text: &str) -> Vec<Span<'_>> {
    let mut spans = Vec::new();
    let mut index = 0usize;
    let mut plain_start = 0usize;

    while index < text.len() {
        let rest = &text[index..];
        let mut found: Option<(Span<'_>, usize)> = None;

        if rest.starts_with("**") || rest.starts_with("__") {
            let marker = &rest[..2];
            if let Some(end) = rest[2..].find(marker) {
                if end > 0 {
                    found = Some((Span::Bold(&rest[2..2 + end]), 2 + end + 2));
                }
            }
        } else if rest.starts_with("~~") {
            if let Some(end) = rest[2..].find("~~") {
                if end > 0 {
                    found = Some((Span::Strike(&rest[2..2 + end]), 2 + end + 2));
                }
            }
        } else if rest.starts_with('`') {
            if let Some(end) = rest[1..].find('`') {
                found = Some((Span::Code(&rest[1..1 + end]), 1 + end + 1));
            }
        } else if rest.starts_with('[') {
            if let Some(close) = rest.find(']') {
                let tail = &rest[close + 1..];
                if let Some(after) = tail.strip_prefix('(') {
                    if let Some(paren) = after.find(')') {
                        let label = &rest[1..close];
                        let url = after[..paren].trim();
                        if !label.is_empty() && !url.is_empty() {
                            found = Some((
                                Span::Link(label, url.to_string()),
                                close + 1 + 1 + paren + 1,
                            ));
                        }
                    }
                }
            }
        } else if rest.starts_with('*') && !rest.starts_with("**") {
            if let Some(end) = rest[1..].find('*') {
                if end > 0 {
                    found = Some((Span::Italic(&rest[1..1 + end]), 1 + end + 1));
                }
            }
        } else if rest.starts_with('_') && !rest.starts_with("__") {
            let previous = text[..index].chars().next_back();
            if !previous.is_some_and(char::is_alphanumeric) {
                if let Some(end) = rest[1..].find('_') {
                    if end > 0 {
                        found = Some((Span::Italic(&rest[1..1 + end]), 1 + end + 1));
                    }
                }
            }
        }

        if let Some((span, consumed)) = found {
            if plain_start < index {
                spans.push(Span::Text(&text[plain_start..index]));
            }
            spans.push(span);
            index += consumed;
            plain_start = index;
        } else {
            index += rest.chars().next().map(char::len_utf8).unwrap_or(1);
        }
    }

    if plain_start < text.len() {
        spans.push(Span::Text(&text[plain_start..]));
    }
    spans
}

fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:")
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    if line.as_bytes().get(hashes) != Some(&b' ') {
        return None;
    }
    Some((hashes, line[hashes..].trim_start()))
}

fn is_rule(line: &str) -> bool {
    matches!(line, "---" | "***" | "___")
}

fn starts_block(line: &str) -> bool {
    line.starts_with("```")
        || line.starts_with("![")
        || heading(line).is_some()
        || is_rule(line)
        || line.starts_with('>')
        || line.starts_with('|')
        || list_item(line).is_some()
}

enum ListItem<'a> {
    Bullet(&'a str),
    Ordered(&'a str, &'a str),
    Task(bool, &'a str),
}

fn list_item(line: &str) -> Option<(usize, ListItem<'_>)> {
    let trimmed = line.trim_start();
    let indent = (line.len() - trimmed.len()) / 2;

    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            let rest = rest.trim_start();
            if let Some(task) = rest.strip_prefix("[ ]") {
                return Some((indent, ListItem::Task(false, task.trim_start())));
            }
            if let Some(task) = rest.strip_prefix("[x]").or_else(|| rest.strip_prefix("[X]")) {
                return Some((indent, ListItem::Task(true, task.trim_start())));
            }
            return Some((indent, ListItem::Bullet(rest)));
        }
    }

    let digits = trimmed.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if digits > 0 {
        let punct = *trimmed.as_bytes().get(digits)?;
        if (punct == b'.' || punct == b')') && trimmed.as_bytes().get(digits + 1) == Some(&b' ') {
            let number = &trimmed[..digits];
            let rest = trimmed[digits + 2..].trim_start();
            return Some((indent, ListItem::Ordered(number, rest)));
        }
    }
    None
}

fn table(lines: &[&str], start: usize) -> Option<(Vec<Vec<String>>, usize)> {
    if start + 1 >= lines.len() {
        return None;
    }
    let header = lines[start].trim();
    if !is_row(header) || !is_separator(lines[start + 1].trim()) {
        return None;
    }

    let mut rows = vec![split_row(header)];
    let mut index = start + 2;
    while index < lines.len() {
        let row = lines[index].trim();
        if !is_row(row) || is_separator(row) {
            break;
        }
        rows.push(split_row(row));
        index += 1;
    }
    Some((rows, index))
}

fn is_row(line: &str) -> bool {
    line.starts_with('|') && line.ends_with('|') && line.matches('|').count() >= 2
}

fn is_separator(line: &str) -> bool {
    is_row(line)
        && line
            .chars()
            .all(|ch| matches!(ch, '|' | '-' | ':' | ' '))
        && line.contains('-')
}

fn split_row(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the renderer inside a headless egui context and hand back what it
    /// produced, so we can tell a drawing from a code listing.
    fn draw(text: &str) -> egui::FullOutput {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| show(ui, text, None));
        })
    }

    #[test]
    fn fences_without_a_language_render_by_content() {
        let svg = draw(
            "```\n<svg viewBox=\"0 0 10 10\"><rect width=\"10\" height=\"10\" fill=\"#fff\"/></svg>\n```\n",
        );
        assert!(!svg.textures_delta.set.is_empty(), "plain fence holding <svg>");

        let flow = draw("```text\ngraph TD\n  A --> B\n```\n");
        assert!(!flow.shapes.is_empty(), "fence labelled text holding mermaid");
    }

    #[test]
    fn an_svg_fence_is_drawn_instead_of_listed() {
        let output = draw(
            "```svg\n<svg viewBox=\"0 0 100 100\"><circle cx=\"50\" cy=\"50\" r=\"40\" fill=\"#61afef\"/></svg>\n```\n",
        );
        assert!(
            !output.textures_delta.set.is_empty(),
            "the rasterised SVG should be uploaded as a texture"
        );
    }

    #[test]
    fn a_mermaid_fence_is_drawn_instead_of_listed() {
        let output = draw("```mermaid\ngraph TD\n  A[Start] --> B{Go?}\n  B -->|yes| C[Done]\n```\n");
        assert!(
            !output.shapes.is_empty(),
            "the flowchart should be painted as shapes"
        );
    }

    fn flat(spans: &[Span<'_>]) -> String {
        spans
            .iter()
            .map(|span| match span {
                Span::Text(text)
                | Span::Bold(text)
                | Span::Italic(text)
                | Span::Strike(text)
                | Span::Code(text) => *text,
                Span::Link(label, _) => label,
            })
            .collect()
    }

    #[test]
    fn inline_markers_keep_every_character_of_the_content() {
        let spans = parse_inline("a **b** c *d* e ~~f~~ g `h` [i](https://x)");
        assert_eq!(flat(&spans), "a b c d e f g h i");
        assert!(matches!(spans[1], Span::Bold("b")));
        assert!(matches!(spans[3], Span::Italic("d")));
        assert!(matches!(spans[5], Span::Strike("f")));
        assert!(matches!(spans[7], Span::Code("h")));
        assert!(matches!(spans[9], Span::Link("i", _)));
    }

    #[test]
    fn unfinished_markers_stay_plain() {
        for sample in ["** x", "`code", "[label](url", "~~gone", "* not italic"] {
            let spans = parse_inline(sample);
            assert_eq!(flat(&spans), sample, "{sample:?}");
        }
    }

    #[test]
    fn lists_tasks_tables_and_fences_are_detected() {
        let (indent, item) = list_item("  - [x] done").expect("task");
        assert_eq!(indent, 1);
        assert!(matches!(item, ListItem::Task(true, "done")));

        let (_, item) = list_item("12. twelfth").expect("ordered");
        assert!(matches!(item, ListItem::Ordered("12", "twelfth")));

        let lines = ["| a | b |", "| --- | --- |", "| 1 | 2 |"];
        let (rows, next) = table(&lines, 0).expect("table");
        assert_eq!(rows.len(), 2);
        assert_eq!(next, 3);

        assert_eq!(heading("### Title"), Some((3, "Title")));
        assert_eq!(heading("#hashtag"), None);
        assert!(is_rule("---"));
    }
}

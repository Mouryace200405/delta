//! Live markdown editor with a Zed-style gutter.
//!
//! Text stays plain markdown — there is no separate preview. A layouter styles
//! the buffer in place while you type: headings, lists, tasks, quotes, fences,
//! rules, bold, italic, strikethrough, inline code, wiki links, links and
//! images. Markdown punctuation is drawn only on the line the caret is on;
//! elsewhere it is laid out transparent, so the raw characters remain in the
//! buffer (cursor mapping and the file on disk stay exact) while the line reads
//! as rendered markdown.
//!
//! A few blocks cannot be expressed with text formats alone, so they are
//! painted from the galley after layout: task checkboxes, blockquote bars and
//! horizontal rules.

use crate::{completion, theme, ui_blocks};
use egui::text::LayoutJob;
use egui::widgets::text_edit::TextEditOutput;
use egui::{Align2, Color32, FontId, OpenUrl, Sense, Stroke, TextFormat};

pub struct EditorResult {
    pub changed: bool,
    pub line: usize,
    pub column: usize,
    /// A table the corner grip asked to resize: its first line (0-based) and
    /// the rows and columns wanted. The note editor applies it.
    pub table_resize: Option<(usize, usize, usize)>,
    /// A `[[note]]` the reader clicked, by name. The note opens it.
    pub open_wiki: Option<String>,
}

pub(crate) struct Faces<'a> {
    pub(crate) body: &'a FontId,
    pub(crate) bold: &'a FontId,
    pub(crate) italic: &'a FontId,
    pub(crate) code: &'a FontId,
}

/// Monospace glyph advances plus the pixel grid epaint rounds cursor positions
/// to. Needed to predict table cell widths exactly: epaint rounds the cursor
/// after every glyph, so a linear `size * 0.62` estimate drifts by whole pixels.
#[derive(Clone, Copy)]
struct Metrics {
    /// Advance of a `MONO_SIZE` glyph (body, bold and italic share it — Lilex
    /// has a uniform 600/1000em advance in every style).
    body: f32,
    /// Advance of a `MONO_SIZE - 1` glyph (the code face).
    code: f32,
    /// Advance of the 0.1px syntax face (hidden markers — rounds to 0).
    tiny: f32,
    /// `egui::Context::pixels_per_point`.
    ppp: f32,
}

impl Metrics {
    /// Advances as egui rasterizes the note font. Read from the installed
    /// fonts, so a font change never leaves stale numbers behind.
    #[cfg(test)]
    fn note_font() -> Self {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        Self::measured_ctx(&ctx)
    }

    /// Read the live advances from the font cache (correct at any zoom).
    fn measured(ui: &egui::Ui) -> Self {
        Self::measured_ctx(ui.ctx())
    }

    fn measured_ctx(ctx: &egui::Context) -> Self {
        let ppp = ctx.pixels_per_point();
        let (body, code, tiny) = ctx.fonts(|fonts| {
            (
                fonts.glyph_width(&FontId::monospace(theme::mono_size()), 'x'),
                fonts.glyph_width(&FontId::monospace(theme::mono_size() - 1.0), 'x'),
                fonts.glyph_width(&FontId::monospace(0.1), 'x'),
            )
        });
        Self {
            body,
            code,
            tiny,
            ppp,
        }
    }

    /// Advance of a glyph in a face of this size (cell faces are only ever
    /// body-sized, code-sized, or the 0.1px syntax face).
    fn advance(&self, size: f32) -> f32 {
        if size < 1.0 {
            self.tiny
        } else if size < theme::mono_size() - 0.5 {
            self.code
        } else {
            self.body
        }
    }

    /// `epaint::Font::round_to_pixel` — snap the cursor to the pixel grid.
    fn round(&self, x: f32) -> f32 {
        (x * self.ppp).round() / self.ppp
    }

    /// Advance the simulated cursor over `text` the way `layout_section` does:
    /// add the advance, then round to the pixel grid.
    fn eat(&self, cursor: &mut f32, text: &str, size: f32) {
        let advance = self.advance(size);
        for _ in text.chars() {
            *cursor += advance;
            *cursor = self.round(*cursor);
        }
    }
}

/// Editor inside its own scroll area (notes fill the window).
/// A find-in-document query: what to mark, and which match is the current one
/// (`current` is the byte offset it starts at).
#[derive(Clone, Copy, Default)]
pub struct Find<'a> {
    pub query: &'a str,
    pub current: Option<usize>,
}

pub fn markdown_editor_scrolling(
    ui: &mut egui::Ui,
    id: egui::Id,
    buf: &mut String,
    active_line: usize,
    base: &std::path::Path,
    find: Find<'_>,
) -> EditorResult {
    editor(ui, id, buf, true, 1, active_line, base, find)
}

/// Editor that grows with its content (the journal card sits in an outer scroll).
pub fn markdown_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    buf: &mut String,
    desired_rows: usize,
    active_line: usize,
    base: &std::path::Path,
    find: Find<'_>,
) -> EditorResult {
    editor(ui, id, buf, false, desired_rows, active_line, base, find)
}

fn editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    buf: &mut String,
    scroll: bool,
    desired_rows: usize,
    active_line: usize,
    base: &std::path::Path,
    find: Find<'_>,
) -> EditorResult {
    let text_size = theme::mono_size();
    let font = FontId::monospace(text_size);
    let line_count = buf.lines().count().max(1);
    let digits = line_count.to_string().len().max(2) as f32;
    let gutter_width = if theme::show_line_numbers() {
        (12.0 + digits * 7.4) * text_size / theme::MONO_SIZE
    } else {
        4.0
    };

    let mut result = EditorResult {
        changed: false,
        line: active_line.max(1),
        column: 1,
        table_resize: None,
        open_wiki: None,
    };

    // Raw markdown punctuation only shows on the caret line while this editor
    // actually has keyboard focus; otherwise an unfocused document would keep
    // its first `#` (or `##`, `>`, …) visible for no reason.
    let focused = ui.memory(|memory| memory.has_focus(id));
    let caret_line = if focused { active_line } else { 0 };

    let mut body = |ui: &mut egui::Ui, result: &mut EditorResult| {
        ui.horizontal_top(|ui| {
            let gutter_left = ui.cursor().left();
            ui.allocate_space(egui::vec2(gutter_width, 0.0));

            // Pictures and diagrams read as pictures, until the caret is inside
            // them. Planned here, where the text area's real width is known: the
            // editor's width less its 11px left margin. A table grid then never
            // runs past the edge of its box.
            let text_width = (ui.available_width() - 11.0).max(120.0);
            // Where the caret is, in chars: the table cell under it shows its
            // raw marks, the way the caret line does outside a table.
            let caret_chars = egui::widgets::text_edit::TextEditState::load(ui.ctx(), id)
                .and_then(|state| state.cursor.char_range())
                .map(|range| range.primary.index);
            // A completion popup takes its keys before the editor sees them, so
            // Enter picks a row instead of adding a line break.
            if focused {
                completion::step(ui.ctx(), id, buf, base);
            }
            let blocks =
                ui_blocks::plan(ui, buf, Some(base), caret_line, text_width, caret_chars);

            let mut layouter = |ui: &egui::Ui, text: &str, wrap_width: f32| {
                let metrics = Metrics::measured(ui);
                let job = styled_job(text, wrap_width, caret_line, metrics, &blocks, find);
                ui.fonts(|fonts| fonts.layout_job(job))
            };

            // Reserved before the text is laid out, so the fenced-block bands
            // land underneath the code instead of covering it. The second slot
            // holds the selection on a phone while the keyboard is closed.
            let band = ui.painter().add(egui::Shape::Noop);
            let sel_band = ui.painter().add(egui::Shape::Noop);

            // A finger taps the page, not a text box: on a phone the editor
            // fills its viewport, so a tap under the last line still opens
            // the keyboard and puts the caret at the end of the note.
            let rows = if scroll && crate::ui_mobile::active() {
                let row = ui.ctx().fonts(|fonts| fonts.row_height(&font)).max(8.0);
                ((ui.available_height() / row).ceil() as usize).max(desired_rows.max(6))
            } else {
                desired_rows
            };

            let output = egui::TextEdit::multiline(buf)
                .id(id)
                .font(font.clone())
                .frame(false)
                // A little air between the line numbers and the text.
                .margin(egui::vec2(11.0, 0.0))
                .desired_width(ui.available_width())
                .desired_rows(rows)
                // Tab indents the note instead of moving focus away.
                .lock_focus(true)
                .layouter(&mut layouter)
                .show(ui);

            // On a phone the page is touched, not the text edit: a tap puts
            // the caret down, a drag scrolls, and a held finger selects a word.
            // This layer sits above the text edit, so the edit never sees a
            // drag and can never select text by accident.
            if crate::ui_mobile::active() {
                // egui drops a text edit's focus when a widget above it is
                // pressed, and this page layer is above the edit. Without this
                // the keyboard would close on every touch of the page.
                // Only the text box itself, not the whole page: in the journal
                // the cards above it share the same scroll area.
                let page = output.response.rect.intersect(ui.clip_rect());
                let press_on_page = ui.input(|input| {
                    input.pointer.any_pressed()
                        && input
                            .pointer
                            .interact_pos()
                            .is_some_and(|pos| page.contains(pos))
                });
                if focused && press_on_page {
                    // A press on the page is not a press "elsewhere": keep the
                    // note's keyboard. egui drops the focus for this one frame,
                    // so the edit cannot announce its input area itself; do it
                    // here, or the keyboard would hide and show again.
                    ui.ctx().memory_mut(|memory| memory.request_focus(id));
                    if let Some(range) = output.state.cursor.char_range() {
                        let cursor = output
                            .galley
                            .from_ccursor(egui::text::CCursor::new(range.primary.index));
                        let caret = output
                            .galley
                            .pos_from_cursor(&cursor)
                            .translate(output.galley_pos.to_vec2());
                        let ime = egui::output::IMEOutput {
                            rect: output.response.rect,
                            cursor_rect: caret,
                        };
                        ui.ctx().output_mut(|out| out.ime = Some(ime));
                    }
                }
                touch_layer(ui, id, &output, buf);
                remember_caret(ui, id, &output);
            }

            result.changed = output.response.changed();
            if let Some((line, column)) = cursor_line_col(buf, &output) {
                result.line = line;
                result.column = column;
            }
            let painted = paint_blocks(ui, &output, buf, caret_line, &blocks, band);
            result.table_resize = painted.table_resize;
            result.open_wiki = painted.open_wiki;
            if painted.toggled {
                // Ticking a checkbox edits the buffer outside TextEdit's own
                // response, so the document must still be marked dirty.
                result.changed = true;
            }
            // A click on a drawn table puts the caret in that cell; a drag on
            // its corner asks the note for more rows or columns.
            let (clicked, resized) = ui_blocks::paint(ui, &output, &blocks, id, buf);
            if let Some(at) = clicked {
                put_caret(ui.ctx(), id, at);
            }
            if resized.is_some() {
                result.table_resize = resized;
            }
            // Fingertip handles at the two ends of a selection, so the user can
            // grow or shrink it without selecting text by accident. A held
            // finger selects without the keyboard, so egui draws no selection
            // of its own; this paints one under the text.
            if crate::ui_mobile::active() {
                paint_selection_band(ui, &output, sel_band, focused);
                selection_handles(ui, id, &output);
            }
            // `[[` names and `#` tags complete under the caret.
            if focused {
                completion::detect(ui.ctx(), id, buf, base);
                if let Some(cursor) = output.cursor_range.map(|range| range.primary) {
                    let rect = output.galley.pos_from_cursor(&cursor);
                    let at = output.galley_pos + egui::vec2(rect.left(), rect.bottom());
                    completion::paint(ui, id, buf, base, at);
                }
            } else {
                completion::close(ui.ctx(), id);
            }
            if theme::show_line_numbers() {
                paint_gutter(ui, &output, gutter_left, caret_line, &blocks);
            }

            // The keyboard covers the bottom of the window, and a caret moved
            // by typing, by a tap or by the keyboard opening must stay in the
            // part still in view. The page scrolls only when the caret or the
            // keyboard changed, so it never drifts while the finger is still.
            if let Some(cursor) = output.cursor_range.map(|range| range.primary) {
                let keyboard = crate::ui_mobile::keyboard();
                let mobile = crate::ui_mobile::active();
                let seen = id.with("caret-seen");
                let before = ui.data(|data| data.get_temp::<(usize, f32)>(seen));
                let moved = before != Some((cursor.ccursor.index, keyboard));
                if moved && (mobile || (focused && keyboard > 0.0)) {
                    ui.data_mut(|data| data.insert_temp(seen, (cursor.ccursor.index, keyboard)));
                    let rect = output.galley.pos_from_cursor(&cursor);
                    let caret = rect.translate(output.galley_pos.to_vec2());
                    let view = ui.clip_rect();
                    if caret.bottom() > view.bottom() - 10.0 || caret.top() < view.top() + 10.0
                    {
                        ui.scroll_to_rect(
                            caret.expand2(egui::vec2(0.0, 44.0)),
                            Some(egui::Align::Center),
                        );
                    }
                }
            }
        });
    };

    let margin = egui::Margin {
        left: 4.0,
        right: 10.0,
        top: 6.0,
        bottom: 10.0,
    };

    if scroll {
        egui::Frame::none()
            .fill(theme::bg_app())
            .inner_margin(margin)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(id.with("scroll"))
                    .auto_shrink([false, false])
                    .show(ui, |ui| body(ui, &mut result));
            });
    } else {
        egui::Frame::none()
            .fill(theme::bg_app())
            .inner_margin(margin)
            .show(ui, |ui| body(ui, &mut result));
    }

    result
}

/// Build a styled layout for the whole buffer. Only colours, fonts and sizes
/// change; the text itself is never modified.
#[cfg(test)]
fn markdown_job(text: &str, wrap_width: f32, active_line: usize) -> LayoutJob {
    styled_job(
        text,
        wrap_width,
        active_line,
        Metrics::note_font(),
        &[],
        Find::default(),
    )
}

/// Byte ranges of `query` inside `text`, case-insensitively.
pub(crate) fn find_matches(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let lowered = text.to_lowercase();
    if lowered.len() != text.len() {
        return Vec::new();
    }
    lowered
        .match_indices(&query.to_lowercase())
        .map(|(start, found)| start..start + found.len())
        .collect()
}

/// Mark every find match in a finished layout, with the current one stronger.
///
/// Only the sections are split; the job's text is untouched, so the caret,
/// line numbers and click positions keep working.
fn mark_find(job: &mut LayoutJob, find: Find<'_>) {
    if find.query.trim().is_empty() {
        return;
    }
    let mut sections = Vec::with_capacity(job.sections.len() + 8);
    for section in &job.sections {
        let body = &job.text[section.byte_range.clone()];
        let mut cursor = section.byte_range.start;
        for range in find_matches(body, find.query) {
            let start = section.byte_range.start + range.start;
            let end = section.byte_range.start + range.end;
            if start > cursor {
                sections.push(egui::text::LayoutSection {
                    leading_space: 0.0,
                    byte_range: cursor..start,
                    format: section.format.clone(),
                });
            }
            let mut marked = section.format.clone();
            marked.background = if find.current == Some(start) {
                theme::accent().gamma_multiply(0.5)
            } else {
                theme::accent().gamma_multiply(0.18)
            };
            sections.push(egui::text::LayoutSection {
                leading_space: 0.0,
                byte_range: start..end,
                format: marked,
            });
            cursor = end;
        }
        if cursor < section.byte_range.end {
            sections.push(egui::text::LayoutSection {
                leading_space: 0.0,
                byte_range: cursor..section.byte_range.end,
                format: section.format.clone(),
            });
        }
    }
    job.sections = sections;
}

fn styled_job(
    text: &str,
    wrap_width: f32,
    active_line: usize,
    metrics: Metrics,
    blocks: &[ui_blocks::Rendered],
    find: Find<'_>,
) -> LayoutJob {
    let body = FontId::monospace(theme::mono_size());
    let code = FontId::monospace(theme::mono_size() - 1.0);
    let bold = theme::bold(theme::mono_size());
    let italic = theme::italic(theme::mono_size());
    let faces = Faces {
        body: &body,
        bold: &bold,
        italic: &italic,
        code: &code,
    };

    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;

    let kinds = table_kinds(text);
    let widths = table_width_map(text);
    let mut fence = false;
    let mut first = true;
    let mut number = 0usize;

    let mut previous_collapsed = false;
    for line in text.split('\n') {
        number += 1;
        let editing = number == active_line;
        let collapsed = ui_blocks::collapse(number - 1, blocks);

        if !first {
            let newline = if previous_collapsed {
                hidden_line()
            } else {
                format(&body, theme::text())
            };
            job.append("\n", 0.0, newline);
        }
        first = false;
        previous_collapsed = collapsed.is_some();

        // A drawn block keeps its characters so cursor mapping stays exact, but
        // they are invisible; its last row grows to hold the picture.
        if let Some((is_last, height)) = collapsed {
            let mut fmt = hidden_line();
            if is_last {
                fmt.line_height = Some(height);
            }
            job.append(line, 0.0, fmt);
            continue;
        }

        let trimmed = line.trim_start();
        let indent_len = line.len() - trimmed.len();
        let indent = &line[..indent_len];

        if trimmed.starts_with("```") {
            // The whole line — indent, fences, language tag, trailing spaces —
            // must reach the galley verbatim or TextEdit cursor indices drift.
            let bg = fence_bg();
            let marker = if editing {
                format_bg(&body, theme::gutter(), bg)
            } else {
                TextFormat {
                    font_id: body.clone(),
                    color: Color32::TRANSPARENT,
                    background: bg,
                    ..Default::default()
                }
            };
            if !indent.is_empty() {
                job.append(indent, 0.0, marker.clone());
            }
            job.append("```", 0.0, marker);
            let rest = &line[indent_len + 3..];
            if !rest.is_empty() {
                let rest_fmt = if editing {
                    format_bg(&code, theme::gutter(), bg)
                } else {
                    format_bg(&code, theme::text_dim(), bg)
                };
                job.append(rest, 0.0, rest_fmt);
            }
            fence = !fence;
            continue;
        }
        if fence {
            highlight_code(&mut job, line, &code, fence_bg(), wrap_width);
            continue;
        }
        if !indent.is_empty() {
            job.append(indent, 0.0, format(&body, theme::text()));
        }
        if trimmed.is_empty() {
            continue;
        }

        if let Some(level) = heading_level(trimmed) {
            // Headings keep their offsets above the body size, so a larger
            // or smaller editor text keeps the same hierarchy.
            let size = theme::mono_size()
                + match level {
                    1 => 5.0,
                    2 => 3.0,
                    3 => 1.5,
                    4 => 0.5,
                    _ => 0.0,
                };
            let font = FontId::monospace(size);
            let bold_font = theme::bold(size);
            let italic_font = theme::italic(size);
            let code_font = FontId::monospace((size - 1.0).max(theme::mono_size() - 1.0));
            let heading = Faces {
                body: &font,
                bold: &bold_font,
                italic: &italic_font,
                code: &code_font,
            };
            // `## ` — hashes plus the space `heading_level` guarantees.
            let split = (level + 1).min(trimmed.len());
            job.append(&trimmed[..split], 0.0, syntax(&body, editing));
            // Inline marks inside a heading work like they do on a plain line.
            push_inline(
                &mut job,
                &trimmed[split..],
                &heading,
                theme::text(),
                editing,
                false,
            );
            continue;
        }

        if let Some(done) = task_state(trimmed) {
            // Tasks render as a real checklist in both states. The bullet slot
            // (`- `) stays two columns wide for the painted box, and `[ ] `
            // takes no width, so the task text starts exactly where bullet
            // text starts, on a line at the start of the note or indented.
            job.append(&trimmed[..2], 0.0, ghost(&body, false));
            let rest = &trimmed[5..];
            let gap = usize::from(rest.starts_with(' '));
            job.append(&trimmed[2..5 + gap], 0.0, syntax(&body, false));
            let color = if done { theme::text_faint() } else { theme::text() };
            push_inline(&mut job, &rest[gap..], &faces, color, editing, done);
            continue;
        }

        if is_bullet(trimmed) {
            // Keep marker width; paint a bullet on top off-cursor.
            job.append(&trimmed[..2], 0.0, ghost(&body, editing));
            push_inline(
                &mut job,
                &trimmed[2..],
                &faces,
                theme::text(),
                editing,
                false,
            );
            continue;
        }

        if let Some(digits) = ordered_marker(trimmed) {
            job.append(&trimmed[..digits], 0.0, ghost(&body, editing));
            push_inline(
                &mut job,
                &trimmed[digits..],
                &faces,
                theme::text(),
                editing,
                false,
            );
            continue;
        }

        if let Some((color, marker_end)) = callout_head(trimmed) {
            // `> [!note] Title`: a coloured label, then a bold title. The body
            // of the callout is painted as a tinted card by `paint_blocks`.
            let label = theme::bold(theme::mono_size());
            job.append("> ", 0.0, ghost(&body, editing));
            job.append(&trimmed[2..marker_end], 0.0, format(&label, color));
            let after = &trimmed[marker_end..];
            let title = after.trim_start();
            if !title.is_empty() {
                let gap = after.len() - title.len();
                job.append(&after[..gap], 0.0, format(&body, theme::text()));
                job.append(title, 0.0, format(&label, theme::text()));
            }
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("> ") {
            // Keep the marker's width so the painted quote bar has room.
            job.append("> ", 0.0, ghost(&body, editing));
            push_inline(&mut job, rest, &faces, theme::text_dim(), editing, false);
            continue;
        }

        if is_rule(trimmed) {
            job.append(trimmed, 0.0, ghost(&body, editing));
            continue;
        }

        if is_table_row(trimmed) {
            push_table_row(&mut job, trimmed, indent, &kinds[number - 1], &widths[number - 1], &faces, &body, editing, &metrics);
            continue;
        }

        push_inline(&mut job, trimmed, &faces, theme::text(), editing, false);
    }

    mark_find(&mut job, find);
    // One pass over the finished text: code, prose and headings all ligate.
    // Table rows stay plain, because their pipes must line up across rows.
    let plain: Vec<bool> = kinds
        .iter()
        .map(|kind| *kind != TableKind::None)
        .collect();
    crate::ligatures::apply_lines(&mut job, &plain);
    job
}

fn is_rule(line: &str) -> bool {
    line == "---" || line == "***" || line == "___"
}

fn is_bullet(line: &str) -> bool {
    (line.starts_with("- ") || line.starts_with("* ") || line.starts_with("+ ")) && task_state(line).is_none()
}

fn is_table_row(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.ends_with('|') && t.matches('|').count() >= 2
}

fn is_table_sep(line: &str) -> bool {
    let t = line.trim();
    if !is_table_row(t) { return false; }
    t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) && t.contains('-')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableKind {
    None,
    Header,
    Sep,
    Body,
}

/// Mark header / separator / body rows so the layouter can style them.
/// Pipe-looking lines inside fenced code blocks are not tables.
fn table_kinds(text: &str) -> Vec<TableKind> {
    let lines: Vec<&str> = text.split('\n').collect();
    let fences = fence_lines(&lines);
    let mut kinds = vec![TableKind::None; lines.len()];
    let mut i = 0usize;
    while i < lines.len() {
        if !fences[i].in_fence && is_table_row(lines[i].trim()) {
            kinds[i] = TableKind::Header;
            i += 1;
            if i < lines.len() && !fences[i].in_fence && is_table_sep(lines[i].trim()) {
                kinds[i] = TableKind::Sep;
                i += 1;
            }
            while i < lines.len()
                && !fences[i].in_fence
                && is_table_row(lines[i].trim())
                && !is_table_sep(lines[i].trim())
            {
                kinds[i] = TableKind::Body;
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    kinds
}

/// Style one table row. Pipes are dimmed, cells keep inline formatting, the
/// header is bold and the separator row leaves a slot for the painted rule.
///
/// Column alignment works by simulating epaint's cursor: every cell is widened
/// with `leading_space` on its closing pipe so the pipe lands exactly at
/// `cell_start + column_width`, no matter how many sections the cell splits
/// into or whether its markers are hidden.
#[allow(clippy::too_many_arguments)]
fn push_table_row(
    job: &mut LayoutJob,
    line: &str,
    indent: &str,
    kind: &TableKind,
    widths: &[usize],
    faces: &Faces,
    body: &FontId,
    editing: bool,
    metrics: &Metrics,
) {
    let sep = *kind == TableKind::Sep;
    let header = *kind == TableKind::Header;
    let header_font = if header { theme::bold(theme::mono_size()) } else { body.clone() };
    let cell_faces = Faces {
        body: &header_font,
        bold: faces.bold,
        italic: faces.italic,
        code: faces.code,
    };
    let color = theme::text();

    // Simulated x position inside the row (indent already occupies the line).
    let mut cursor = 0.0f32;
    metrics.eat(&mut cursor, indent, theme::mono_size());

    let mut start = 0usize;
    let mut col = 0usize;
    for (idx, ch) in line.char_indices() {
        if ch != '|' { continue; }
        if idx > start {
            let cell = &line[start..idx];
            let len = cell.chars().count();
            let target = widths.get(col).copied().unwrap_or(len);
            let from = job.sections.len();
            if sep {
                job.append(cell, 0.0, ghost(body, editing));
            } else {
                push_inline(job, cell, &cell_faces, color, editing, false);
            }
            let cell_start = cursor;
            for section in &job.sections[from..] {
                let size = section.format.font_id.size;
                let text = job.text[section.byte_range.clone()].to_string();
                metrics.eat(&mut cursor, &text, size);
            }
            // Park the pipe at `cell_start + column width`, whatever the cell
            // actually rendered to. Negative leads pull it back when the cell
            // came out wider than the column.
            let lead = cell_start + target as f32 * metrics.body - cursor;
            job.append("|", lead, ghost(body, editing));
            cursor += lead;
            metrics.eat(&mut cursor, "|", theme::mono_size());
            col += 1;
        } else {
            job.append("|", 0.0, ghost(body, editing));
            metrics.eat(&mut cursor, "|", theme::mono_size());
        }
        start = idx + 1;
    }
    if start < line.len() {
        // Defensive: `is_table_row` requires a trailing pipe, so this only
        // triggers for a malformed row, which then cannot be widened anyway.
        let cell = &line[start..];
        if sep {
            job.append(cell, 0.0, ghost(body, editing));
        } else {
            push_inline(job, cell, &cell_faces, color, editing, false);
        }
    }
}

fn table_width_map(text: &str) -> Vec<Vec<usize>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let fences = fence_lines(&lines);
    let mut map = vec![Vec::new(); lines.len()];
    let mut i = 0usize;
    while i < lines.len() {
        if fences[i].in_fence || !is_table_row(lines[i].trim()) { i += 1; continue; }
        let start = i;
        while i < lines.len() && !fences[i].in_fence && is_table_row(lines[i].trim()) { i += 1; }
        let widths = table_col_widths(&lines[start..i]);
        map[start..i].fill(widths.clone());
    }
    map
}

fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    if line.as_bytes().get(hashes) == Some(&b' ') {
        Some(hashes)
    } else {
        None
    }
}

/// `- [ ] x` / `- [x] x` / `* [ ] x` → Some(done). The prefix is always five bytes.
fn task_state(line: &str) -> Option<bool> {
    let bytes = line.as_bytes();
    if bytes.len() < 5 || bytes[4] != b']' {
        return None;
    }
    let bullet_ok = matches!(bytes[0], b'-' | b'*' | b'+') && bytes[1] == b' ' && bytes[2] == b'[';
    if !bullet_ok {
        return None;
    }
    match bytes[3] {
        b' ' => Some(false),
        b'x' | b'X' => Some(true),
        _ => None,
    }
}

/// Length of a leading `1. ` / `12) ` marker, including trailing space.
fn ordered_marker(line: &str) -> Option<usize> {
    let digits = line.bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let punct = *line.as_bytes().get(digits)?;
    if punct != b'.' && punct != b')' {
        return None;
    }
    if line.as_bytes().get(digits + 1) == Some(&b' ') {
        Some(digits + 2)
    } else {
        None
    }
}

/// Format for a line drawn as a picture: the characters stay where they are
/// (cursor mapping keeps working) but take no visible space.
fn hidden_line() -> TextFormat {
    TextFormat {
        font_id: FontId::monospace(0.1),
        color: Color32::TRANSPARENT,
        ..Default::default()
    }
}

fn format(font: &FontId, color: Color32) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    }
}

fn fence_bg() -> Color32 {
    theme::bg_card()
}

fn format_bg(font: &FontId, color: Color32, bg: Color32) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        background: bg,
        ..Default::default()
    }
}

fn styled(font: &FontId, color: Color32, struck: bool) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        strikethrough: if struck {
            Stroke::new(1.0, color)
        } else {
            Stroke::NONE
        },
        ..Default::default()
    }
}

/// Punctuation that disappears when the caret is elsewhere.
fn syntax(font: &FontId, editing: bool) -> TextFormat {
    if editing {
        format(font, theme::gutter())
    } else {
        TextFormat {
            font_id: FontId::monospace(0.1),
            color: Color32::TRANSPARENT,
            ..Default::default()
        }
    }
}

/// Punctuation that must keep its width (the box/bar/rule is painted in it).
fn ghost(font: &FontId, editing: bool) -> TextFormat {
    if editing {
        format(font, theme::gutter())
    } else {
        TextFormat {
            font_id: font.clone(),
            color: Color32::TRANSPARENT,
            ..Default::default()
        }
    }
}

/// `> [!note] Title` → the type's colour and the byte where its marker ends.
fn callout_head(line: &str) -> Option<(Color32, usize)> {
    let rest = line.strip_prefix("> [!")?;
    let close = rest.find(']')?;
    let name = rest[..close].trim().to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    let color = match name.as_str() {
        "note" | "info" | "abstract" | "summary" | "todo" | "question" | "help" => theme::accent(),
        "tip" | "hint" | "important" | "success" | "check" | "done" => theme::ok(),
        "warning" | "caution" | "attention" => theme::warn(),
        "danger" | "error" | "failure" | "fail" | "bug" | "missing" => theme::danger(),
        "example" => theme::math(),
        "quote" | "cite" => theme::text_dim(),
        _ => theme::accent(),
    };
    Some((color, close + 5))
}

/// The colour of the callout each buffer line belongs to, if any. A callout
/// runs from its `> [!type]` line through the quote lines under it, and ends
/// at the first line that is not a quote.
fn callout_lines(lines: &[&str]) -> Vec<Option<Color32>> {
    let mut out = vec![None; lines.len()];
    let mut current: Option<Color32> = None;
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if let Some((color, _)) = callout_head(trimmed) {
            current = Some(color);
            out[index] = current;
        } else if trimmed.starts_with('>') {
            out[index] = current;
        } else {
            current = None;
        }
    }
    out
}

/// Scan one line of inline markdown into styled runs.
fn push_inline(
    job: &mut LayoutJob,
    text: &str,
    faces: &Faces,
    color: Color32,
    editing: bool,
    struck: bool,
) {
    let plain = styled(faces.body, color, struck);
    let bold = styled(faces.bold, color, struck);
    let italic = styled(faces.italic, color, struck);
    let strike = styled(faces.body, color, true);
    // `==marked==` gets a soft accent wash behind the words.
    let marked = TextFormat {
        background: theme::tint(theme::accent(), 44),
        ..styled(faces.body, color, struck)
    };

    let mut index = 0usize;
    while index < text.len() {
        let rest = &text[index..];
        let previous = text[..index].chars().next_back();
        let mut consumed = None;

        if rest.starts_with('`') {
            consumed = inline_code(job, rest, faces, editing);
        }
        if consumed.is_none() && rest.starts_with('$') && !rest.starts_with("$$") {
            consumed = inline_math(job, rest, faces, editing);
        }
        if consumed.is_none() && rest.starts_with("**") {
            consumed = delimited(job, rest, "**", &bold, faces, editing);
        }
        if consumed.is_none() && rest.starts_with("__") {
            consumed = delimited(job, rest, "__", &bold, faces, editing);
        }
        if consumed.is_none() && rest.starts_with("~~") {
            consumed = delimited(job, rest, "~~", &strike, faces, editing);
        }
        if consumed.is_none() && rest.starts_with("==") {
            consumed = delimited(job, rest, "==", &marked, faces, editing);
        }
        if consumed.is_none() && rest.starts_with("[[") {
            consumed = wiki(job, rest, faces, editing);
        }
        if consumed.is_none() && rest.starts_with("![") {
            consumed = image(job, rest, faces, editing);
        }
        if consumed.is_none() && rest.starts_with('[') {
            consumed = link(job, rest, faces, editing);
        }
        if consumed.is_none() && rest.starts_with('*') && !rest.starts_with("**") {
            consumed = delimited(job, rest, "*", &italic, faces, editing);
        }
        if consumed.is_none()
            && rest.starts_with('_')
            && !rest.starts_with("__")
            && !previous.is_some_and(char::is_alphanumeric)
        {
            consumed = delimited(job, rest, "_", &italic, faces, editing);
        }

        if let Some(len) = consumed {
            index += len;
            continue;
        }

        let next = rest
            .char_indices()
            .skip(1)
            .find(|(_, ch)| matches!(ch, '`' | '*' | '_' | '~' | '[' | '!' | '=' | '$'))
            .map(|(offset, _)| index + offset)
            .unwrap_or(text.len());
        job.append(&text[index..next], 0.0, plain.clone());
        index = next;
    }
}

/// `$x^2$` reads as math: the dollars hide and the formula reads in violet.
/// The characters stay in the galley, so the caret and the file keep them.
fn inline_math(job: &mut LayoutJob, rest: &str, faces: &Faces, editing: bool) -> Option<usize> {
    let after = rest.strip_prefix('$')?;
    let end = after.find('$')?;
    let body = &after[..end];
    if body.trim().is_empty() || body.contains('\n') {
        return None;
    }
    job.append("$", 0.0, syntax(faces.body, editing));
    job.append(
        body,
        0.0,
        TextFormat {
            font_id: faces.italic.clone(),
            color: theme::math(),
            ..Default::default()
        },
    );
    job.append("$", 0.0, syntax(faces.body, editing));
    Some(end + 2)
}

fn inline_code(job: &mut LayoutJob, rest: &str, faces: &Faces, editing: bool) -> Option<usize> {
    let after = rest.strip_prefix('`')?;
    let end = after.find('`')?;
    job.append("`", 0.0, syntax(faces.body, editing));
    job.append(
        &after[..end],
        0.0,
        TextFormat {
            font_id: faces.code.clone(),
            color: theme::accent_soft(),
            background: theme::bg_card(),
            ..Default::default()
        },
    );
    job.append("`", 0.0, syntax(faces.body, editing));
    Some(1 + end + 1)
}

/// `**bold**`, `__bold__`, `~~strike~~`, `*italic*`, `_italic_`.
fn delimited(
    job: &mut LayoutJob,
    rest: &str,
    delim: &str,
    style: &TextFormat,
    faces: &Faces,
    editing: bool,
) -> Option<usize> {
    let after = rest.strip_prefix(delim)?;
    let end = after.find(delim)?;
    let content = &after[..end];
    if content.is_empty()
        || content.starts_with(char::is_whitespace)
        || content.ends_with(char::is_whitespace)
    {
        return None;
    }
    job.append(delim, 0.0, syntax(faces.body, editing));
    job.append(content, 0.0, style.clone());
    job.append(delim, 0.0, syntax(faces.body, editing));
    Some(delim.len() + end + delim.len())
}

fn wiki(job: &mut LayoutJob, rest: &str, faces: &Faces, editing: bool) -> Option<usize> {
    let after = rest.strip_prefix("[[")?;
    let end = after.find("]]")?;
    job.append("[[", 0.0, syntax(faces.body, editing));
    job.append(
        &after[..end],
        0.0,
        styled(faces.bold, theme::accent(), false),
    );
    job.append("]]", 0.0, syntax(faces.body, editing));
    Some(2 + end + 2)
}

/// `[label](url)` → the label, underlined; the destination is punctuation.
fn link(job: &mut LayoutJob, rest: &str, faces: &Faces, editing: bool) -> Option<usize> {
    let after = rest.strip_prefix('[')?;
    let close = after.find(']')?;
    let label = &after[..close];
    if label.is_empty() {
        return None;
    }
    let tail = after[close + 1..].strip_prefix('(')?;
    let end = tail.find(')')?;
    if tail[..end].trim().is_empty() {
        return None;
    }

    let consumed = close + end + 4;
    job.append("[", 0.0, syntax(faces.body, editing));
    job.append(
        label,
        0.0,
        TextFormat {
            font_id: faces.body.clone(),
            color: theme::accent(),
            underline: Stroke::new(1.0, theme::accent()),
            ..Default::default()
        },
    );
    job.append(&rest[1 + close..consumed], 0.0, syntax(faces.body, editing));
    Some(consumed)
}

/// `![alt](url)` → the alt text in italic; the destination is punctuation.
fn image(job: &mut LayoutJob, rest: &str, faces: &Faces, editing: bool) -> Option<usize> {
    let after = rest.strip_prefix("![")?;
    let close = after.find(']')?;
    let alt = &after[..close];
    let tail = after[close + 1..].strip_prefix('(')?;
    let end = tail.find(')')?;

    let consumed = close + end + 5;
    job.append("![", 0.0, syntax(faces.body, editing));
    job.append(alt, 0.0, styled(faces.italic, theme::accent_soft(), false));
    job.append(&rest[2 + close..consumed], 0.0, syntax(faces.body, editing));
    Some(consumed)
}

/// One table cell laid out the way the editor lays out a line of the note: a
/// leading heading, bullet, task, ordered or quote marker gets its marker
/// styled, and everything after it goes through the same inline scan, so bold,
/// italic, strike, highlight, code, wiki links, links and images all work
/// inside a cell exactly as they work in a line.
///
/// The second value is the source char of every drawn char. A cell always lays
/// out all of its own characters, in order, so that map is the identity; the
/// caret can then sit on its letter.
pub(crate) fn cell_job(
    cell: &str,
    faces: &Faces,
    color: Color32,
    editing: bool,
    wrap: f32,
) -> (LayoutJob, Vec<usize>) {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let mut rest = cell;
    let mut rest_color = color;
    let mut struck = false;
    let mut marker = 0usize;

    if let Some(level) = heading_level(cell) {
        // `# ` … `###### ` open a heading inside the cell, as on a line.
        let size = match level {
            1 => 18.0,
            2 => 16.0,
            3 => 14.5,
            4 => 13.5,
            _ => 13.0,
        };
        marker = (level + 1).min(cell.len());
        rest = &cell[marker..];
        let body = FontId::monospace(size);
        let bold = theme::bold(size);
        let italic = theme::italic(size);
        let heading = Faces {
            body: &body,
            bold: &bold,
            italic: &italic,
            code: faces.code,
        };
        job.append(&cell[..marker], 0.0, syntax(faces.body, editing));
        push_inline(&mut job, rest, &heading, color, editing, false);
    } else {
        if let Some(done) = task_state(cell) {
            marker = 5;
            struck = done;
            rest_color = if done { theme::text_faint() } else { color };
        } else if is_bullet(cell) {
            marker = 2;
        } else if let Some(len) = ordered_marker(cell) {
            marker = len;
        } else if cell.starts_with("> ") {
            marker = 2;
            rest_color = theme::text_dim();
        }
        if marker > 0 {
            job.append(&cell[..marker], 0.0, syntax(faces.body, editing));
            rest = &cell[marker..];
        }
        push_inline(&mut job, rest, faces, rest_color, editing, struck);
    }

    // Every character of the cell is laid out once, in order; a mismatch would
    // put the caret on the wrong letter, so keep it visible in tests.
    debug_assert_eq!(job.text, cell, "a cell lays out all of its own text");
    let map = (0..cell.chars().count()).collect();
    (job, map)
}

/// Put the caret at a char offset and hand the editor the keyboard, so a click
/// on a drawn table opens its source at the cell that was clicked.
fn put_caret(ctx: &egui::Context, id: egui::Id, at: usize) {
    put_selection(ctx, id, at, at);
}

/// Select `from..to` (char offsets) and give the editor the keyboard.
fn put_selection(ctx: &egui::Context, id: egui::Id, from: usize, to: usize) {
    select(ctx, id, from, to, true);
}

/// Select `from..to` (char offsets) and keep the keyboard as it is. A held
/// finger and a handle drag choose text; the user did not ask to type, so the
/// keyboard must not open.
fn select_only(ctx: &egui::Context, id: egui::Id, from: usize, to: usize) {
    select(ctx, id, from, to, false);
}

fn select(ctx: &egui::Context, id: egui::Id, from: usize, to: usize, keyboard: bool) {
    let mut state = egui::widgets::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(from),
            egui::text::CCursor::new(to),
        )));
    state.store(ctx, id);
    if keyboard {
        ctx.memory_mut(|memory| memory.request_focus(id));
    }
    ctx.request_repaint();
}

/// How long a finger must stay down to select the word under it, in seconds.
const HOLD: f64 = 0.45;

/// The phone's touch layer over the note. It sits above the text edit, so the
/// edit never sees a drag and can never select text by accident:
///
/// - a tap puts the caret under the finger and opens the keyboard;
/// - a drag scrolls the page;
/// - a finger held still selects the word under it, and the copy menu appears
///   over that word (see `ui_notes`).
fn touch_layer(ui: &mut egui::Ui, id: egui::Id, output: &TextEditOutput, buf: &str) {
    // The touch layer covers the text box only. A scroll area's clip rect is
    // the whole viewport, and in the journal that would put the free-writing
    // layer over the morning and todo cards above it: every tap there would
    // move the caret in the free writing instead.
    let view = output.response.rect.intersect(ui.clip_rect());
    // Not focusable: a press on the page must never take the keyboard away
    // from the note.
    let touch = Sense {
        click: true,
        drag: true,
        focusable: false,
    };
    let response = ui.interact(view, id.with("phone-touch"), touch);
    let press = id.with("phone-press");

    if response.dragged() {
        // A finger drag scrolls the page, exactly as the scroll bar would. The
        // selection stays, but its popup goes away: a key must not be pressed
        // by accident while the page moves.
        let delta = ui.input(|input| input.pointer.delta());
        ui.scroll_with_delta(delta);
        ui.data_mut(|data| {
            data.remove_temp::<(egui::Pos2, f64, bool)>(press);
            data.remove_temp::<bool>(id.with("phone-menu"));
            data.insert_temp(id.with("phone-menu-off"), true);
        });
        return;
    }

    if response.is_pointer_button_down_on() {
        let (pos, time) = ui.input(|input| (input.pointer.interact_pos(), input.time));
        let Some(pos) = pos else { return };
        // The hold timer needs frames of its own, because a still finger sends
        // no events.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(30));
        match ui.data(|data| data.get_temp::<(egui::Pos2, f64, bool)>(press)) {
            None => ui.data_mut(|data| data.insert_temp(press, (pos, time, false))),
            Some((_, _, true)) => {}
            Some((start, at, false)) => {
                // A little slack for a fingertip that trembles.
                if (pos - start).length() < 14.0 && time - at > HOLD {
                    // A word under the finger is selected; blank paper takes
                    // the caret there, and the popup still opens with Paste
                    // and All. A hold never opens the keyboard, not even on
                    // the last line or on empty paper: to type, tap.
                    if !select_word(ui.ctx(), id, output, buf, start) {
                        let at = caret_at_tap(output, start, buf);
                        select_only(ui.ctx(), id, at, at);
                    }
                    ui.data_mut(|data| {
                        data.insert_temp(id.with("phone-menu"), true);
                        data.remove_temp::<bool>(id.with("phone-menu-off"));
                        data.insert_temp(press, (start, at, true));
                    });
                }
            }
        }
        return;
    }

    // The finger is up. A tap on the page moves the caret, unless it was a hold
    // that already selected a word.
    let held = ui
        .data(|data| data.get_temp::<(egui::Pos2, f64, bool)>(press))
        .is_some_and(|(_, _, held)| held);
    ui.data_mut(|data| data.remove_temp::<(egui::Pos2, f64, bool)>(press));
    if held {
        return;
    }
    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let at = caret_at_tap(output, pos, buf);
            ui.data_mut(|data| {
                data.remove_temp::<bool>(id.with("phone-menu"));
                data.remove_temp::<bool>(id.with("phone-menu-off"));
            });
            put_caret(ui.ctx(), id, at);
        }
    }
}

/// The two fingertip handles at the ends of a selection, the way Android draws
/// them. They are registered after the page layer, so a drag on one moves that
/// end of the selection instead of scrolling the page.
fn selection_handles(ui: &mut egui::Ui, id: egui::Id, output: &TextEditOutput) {
    // The stored state also carries a selection while the note has no
    // keyboard, when egui's own `cursor_range` is empty.
    let Some(range) = output.state.cursor.char_range() else {
        return;
    };
    let len = output.galley.text().chars().count();
    let (one, two) = (
        range.primary.index.min(len),
        range.secondary.index.min(len),
    );
    let (start, end) = (one.min(two), one.max(two));
    if start == end {
        return;
    }
    let at = |index: usize| {
        let cursor = output
            .galley
            .from_ccursor(egui::text::CCursor::new(index));
        output
            .galley
            .pos_from_cursor(&cursor)
            .translate(output.galley_pos.to_vec2())
    };
    let first = at(start);
    let last = at(end);
    let reach = 9.0;
    let head = 6.0;
    let first_head = egui::pos2(first.left(), first.bottom() + reach);
    let last_head = egui::pos2(last.left(), last.bottom() + reach);
    let hit = egui::vec2(34.0, 34.0);
    // A handle drag moves the selection; it must not move the keyboard.
    let handle = Sense {
        click: false,
        drag: true,
        focusable: false,
    };
    let drag_start = ui.interact(
        egui::Rect::from_center_size(first_head, hit),
        id.with("handle-start"),
        handle,
    );
    let drag_end = ui.interact(
        egui::Rect::from_center_size(last_head, hit),
        id.with("handle-end"),
        handle,
    );

    let pointer = ui.input(|input| input.pointer.interact_pos());
    let moving = if drag_start.dragged() {
        Some(end)
    } else if drag_end.dragged() {
        Some(start)
    } else {
        None
    };
    if let (Some(anchor), Some(pos)) = (moving, pointer) {
        let index = output
            .galley
            .cursor_from_pos(pos - output.galley_pos)
            .ccursor
            .index
            .min(len);
        select_only(ui.ctx(), id, anchor, index);
    }

    let painter = ui.painter();
    for (line, head_at) in [(first, first_head), (last, last_head)] {
        painter.line_segment(
            [egui::pos2(head_at.x, line.bottom()), head_at],
            Stroke::new(2.0, theme::accent()),
        );
        painter.circle_filled(head_at, head, theme::accent());
        painter.circle_stroke(head_at, head, Stroke::new(1.0, theme::bg_app()));
    }
}

/// Select the word under `pos`, the way a held finger does on Android. A point
/// on blank text selects nothing.
fn select_word(
    ctx: &egui::Context,
    id: egui::Id,
    output: &TextEditOutput,
    buf: &str,
    pos: egui::Pos2,
) -> bool {
    let chars: Vec<char> = buf.chars().collect();
    let len = chars.len();
    if len == 0 {
        return false;
    }
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '\'' || ch == '-';
    let mut at = caret_at_tap(output, pos, buf).min(len - 1);
    // A finger on the gap just after a word still picks that word.
    if !is_word(chars[at]) && at > 0 && is_word(chars[at - 1]) {
        at -= 1;
    }
    if !is_word(chars[at]) {
        return false;
    }
    let mut from = at;
    while from > 0 && is_word(chars[from - 1]) {
        from -= 1;
    }
    let mut to = at + 1;
    while to < len && is_word(chars[to]) {
        to += 1;
    }
    select_only(ctx, id, from, to);
    true
}

/// Remember where the caret is drawn, so the phone copy menu can sit over it.
/// Read from the stored state, so it also works while the note has no
/// keyboard: a held finger selects a word and keeps the keyboard closed.
fn remember_caret(ui: &egui::Ui, id: egui::Id, output: &TextEditOutput) {
    let key = id.with("caret-rect");
    let sel_key = id.with("sel-rect");
    let Some(range) = output.state.cursor.char_range() else {
        ui.data_mut(|data| {
            data.insert_temp(key, egui::Rect::ZERO);
            data.insert_temp(sel_key, egui::Rect::ZERO);
        });
        return;
    };
    let at = |index: usize| {
        let cursor = output
            .galley
            .from_ccursor(egui::text::CCursor::new(index));
        output
            .galley
            .pos_from_cursor(&cursor)
            .translate(output.galley_pos.to_vec2())
    };
    let caret = at(range.primary.index);
    // The popup sits around the whole selection, not just around the caret.
    let selection = at(range.primary.index).union(at(range.secondary.index));
    ui.data_mut(|data| {
        data.insert_temp(key, caret);
        data.insert_temp(sel_key, selection);
    });
}

/// Draw the selected text under the galley. egui paints a selection only for a
/// focused text edit, and on a phone a held finger selects a word while the
/// keyboard stays closed.
fn paint_selection_band(
    ui: &egui::Ui,
    output: &TextEditOutput,
    band: egui::layers::ShapeIdx,
    focused: bool,
) {
    if focused {
        return;
    }
    let Some(range) = output.state.cursor.char_range() else {
        return;
    };
    let (one, two) = (range.primary.index, range.secondary.index);
    let (from, to) = (one.min(two), one.max(two));
    if from == to {
        return;
    }
    let start = output.galley.from_ccursor(egui::text::CCursor::new(from));
    let end = output.galley.from_ccursor(egui::text::CCursor::new(to));
    let (min, max) = (start.rcursor, end.rcursor);
    let color = theme::accent().gamma_multiply(0.32);
    let mut shapes = Vec::new();
    for row_index in min.row..=max.row {
        let Some(row) = output.galley.rows.get(row_index) else {
            break;
        };
        let left = if row_index == min.row {
            row.x_offset(min.column)
        } else {
            row.rect.left()
        };
        let right = if row_index == max.row {
            row.x_offset(max.column)
        } else {
            row.rect.right()
        };
        let rect = egui::Rect::from_min_max(
            egui::pos2(left, row.rect.top()),
            egui::pos2(right.max(left + 2.0), row.rect.bottom()),
        )
        .translate(output.galley_pos.to_vec2());
        shapes.push(egui::Shape::rect_filled(
            rect,
            egui::Rounding::same(2.0),
            color,
        ));
    }
    ui.painter().set(band, egui::Shape::Vec(shapes));
}

/// The char offset nearest a tap, clamped to the buffer. A tap below the last
/// line goes to the end of the file.
fn caret_at_tap(output: &TextEditOutput, pos: egui::Pos2, buf: &str) -> usize {
    let end = buf.chars().count();
    if pos.y > output.galley_pos.y + output.galley.rect.bottom() {
        return end;
    }
    let local = pos - output.galley_pos;
    let cursor = output.galley.cursor_from_pos(local);
    cursor.ccursor.index.min(end)
}

/// Which buffer line each galley row belongs to. Wrapped continuation rows map
/// to the same line as their first row with `first == false`.
struct RowLine {
    line0: usize,
    first: bool,
}

fn row_line_map(rows: &[egui::epaint::text::Row]) -> Vec<RowLine> {
    let mut out = Vec::with_capacity(rows.len());
    let mut line0 = 0usize;
    let mut new_line = true;
    for row in rows {
        out.push(RowLine {
            line0,
            first: new_line,
        });
        new_line = row.ends_with_newline;
        if new_line {
            line0 += 1;
        }
    }
    out
}

/// Checkboxes, bullets, quote bars, rules and fence backgrounds painted from the
/// galley rows after layout.
fn paint_blocks(
    ui: &mut egui::Ui,
    output: &TextEditOutput,
    buf: &mut String,
    active_line: usize,
    blocks: &[ui_blocks::Rendered],
    band: egui::layers::ShapeIdx,
) -> Painted {
    let clip = ui.clip_rect().intersect(output.text_clip_rect);
    let painter = ui.painter().with_clip_rect(clip);
    let lines: Vec<String> = buf.split('\n').map(|s| s.to_string()).collect();
    let line_refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
    let fence_map = fence_lines(&line_refs);
    let callouts = callout_lines(&line_refs);
    let row_map = row_line_map(&output.galley.rows);

    let mut clicked_task: Option<usize> = None;
    let mut open_wiki: Option<String> = None;
    let mut bands: Vec<egui::Shape> = Vec::new();
    // Tables are resized by a grip on desktop; the phone keeps none.
    let mut frames: Vec<TableFrame> = Vec::new();

    for (ri, row) in output.galley.rows.iter().enumerate() {
        let row_line = &row_map[ri];
        let line0 = row_line.line0;
        let Some(text) = line_refs.get(line0) else {
            continue;
        };
        let line = line0 + 1;

        let top = output.galley_pos.y + row.rect.top();
        let bottom = output.galley_pos.y + row.rect.bottom();
        let left = output.galley_pos.x + row.rect.left();

        // A callout is a tinted card with a coloured bar on its left; both go
        // under the text, so the notes inside stay easy to read.
        if let Some(color) = callouts.get(line0).copied().flatten() {
            let left = output.text_clip_rect.left();
            let right = output.galley_pos.x + output.galley.rect.width();
            let band = egui::Rect::from_min_max(
                egui::pos2(left, top),
                egui::pos2(right.min(output.text_clip_rect.right()), bottom),
            );
            bands.push(egui::Shape::rect_filled(
                band,
                egui::Rounding::ZERO,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 26),
            ));
            bands.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(left, top),
                    egui::pos2(left + 2.5, bottom),
                ),
                egui::Rounding::ZERO,
                color,
            ));
        }

        let in_fence = fence_map.get(line0).is_some_and(|f| f.in_fence);
        if in_fence {
            // Every row of the fence gets the band, wrapped rows included.
            bands.push(egui::Shape::rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(output.text_clip_rect.left(), top),
                    egui::pos2(output.text_clip_rect.right(), bottom),
                ),
                egui::Rounding::ZERO,
                fence_bg(),
            ));
        }

        if !row_line.first {
            continue;
        }
        // Code inside a fence is code — no task boxes, bullets, quote bars,
        // rules or table grid on top of it.
        if in_fence {
            continue;
        }

        let trimmed = text.trim_start();

        // Where the table's grip goes: measured on every frame, whatever the
        // caret is doing, so the grip stays put while the table is edited. A
        // table drawn as a grid block keeps its own controls instead.
        if is_table_row(trimmed) && ui_blocks::collapse(line0, blocks).is_none() {
            note_table(&mut frames, output, row, &line_refs, line0, top, bottom);
        }

        if let Some(done) = task_state(trimmed) {
            // A checklist is always a checklist: the box stays visible (and
            // clickable) on the caret line too, so ticking never needs an `x`.
            // The box starts where the line's text starts (clear of the line
            // number) and is small enough to leave a real gap before the text,
            // which starts in the same column as bullet text.
            let indent_chars = text.chars().count() - trimmed.chars().count();
            let Some(marker) = row.glyphs.get(indent_chars) else {
                continue;
            };
            let center = egui::pos2(
                output.galley_pos.x + marker.pos.x + 5.25,
                top + row.rect.height() * 0.5,
            );
            let color = if done { theme::accent() } else { theme::text_dim() };
            let box_rect = egui::Rect::from_center_size(center, egui::vec2(8.0, 8.0));
            let resp = ui.interact(
                box_rect.expand(4.0),
                ui.id().with(("task", line, text)),
                // Ticking a box must not take the keyboard away from the note.
                Sense {
                    click: true,
                    drag: false,
                    focusable: false,
                },
            );
            if resp.clicked() {
                clicked_task = Some(line0);
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            painter.rect_filled(box_rect, egui::Rounding::same(2.0), theme::bg_app());
            painter.rect_stroke(
                box_rect,
                egui::Rounding::same(2.0),
                Stroke::new(1.0, color),
            );
            if done {
                let tick = Stroke::new(1.3, color);
                painter.line_segment(
                    [
                        egui::pos2(box_rect.left() + 1.6, center.y + 0.2),
                        egui::pos2(box_rect.left() + 3.4, box_rect.bottom() - 2.0),
                    ],
                    tick,
                );
                painter.line_segment(
                    [
                        egui::pos2(box_rect.left() + 3.4, box_rect.bottom() - 2.0),
                        egui::pos2(box_rect.right() - 1.4, box_rect.top() + 2.0),
                    ],
                    tick,
                );
            }
            if let Some(target) = paint_link_hits(ui, output, row, text, line, top) {
                open_wiki.get_or_insert(target);
            }
            continue;
        }

        if line == active_line {
            continue;
        }

        if is_bullet(trimmed) {
            let indent_chars = text.chars().count() - trimmed.chars().count();
            if let Some(g) = row.glyphs.get(indent_chars) {
                let cx = output.galley_pos.x + g.pos.x + g.advance_width * 0.5;
                let cy = top + row.rect.height() * 0.56;
                painter.circle_filled(egui::pos2(cx, cy), 2.2, theme::text_dim());
            }
        } else if ordered_marker(trimmed).is_some() {
            let indent_chars = text.chars().count() - trimmed.chars().count();
            if let Some(g) = row.glyphs.get(indent_chars) {
                let num: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
                painter.text(
                    egui::pos2(output.galley_pos.x + g.pos.x, top + row.rect.height() * 0.5),
                    Align2::LEFT_CENTER,
                    format!("{num}."),
                    FontId::monospace(theme::mono_size()),
                    theme::text_dim(),
                );
            }
        } else if trimmed.starts_with("> ") && callouts.get(line0).copied().flatten().is_none() {
            // Tint only the quoted text, not the whole editor width — the
            // full-width band read as a leftover block behind the line.
            let text_end = row
                .glyphs
                .last()
                .map(|glyph| output.galley_pos.x + glyph.pos.x + glyph.advance_width)
                .unwrap_or(left)
                + 6.0;
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(left, top),
                    egui::pos2(text_end.min(clip.right()), bottom),
                ),
                egui::Rounding::ZERO,
                theme::tint(theme::accent(), 10),
            );
            painter.line_segment(
                [
                    egui::pos2(left + 1.0, top + 2.0),
                    egui::pos2(left + 1.0, bottom - 2.0),
                ],
                Stroke::new(2.0, theme::accent()),
            );
        } else if is_rule(trimmed) {
            let y = top + row.rect.height() * 0.5;
            painter.line_segment(
                [
                    egui::pos2(left, y),
                    egui::pos2(left + output.galley.rect.width(), y),
                ],
                Stroke::new(1.0, theme::line_soft()),
            );
        } else if is_table_row(trimmed) {
            paint_table_row(ui, output, row, &line_refs, line0, top, bottom);
        }

        if let Some(target) = paint_link_hits(ui, output, row, text, line, top) {
            open_wiki.get_or_insert(target);
        }
    }

    let toggled = clicked_task.is_some();
    if let Some(line_idx) = clicked_task {
        toggle_task_at_line(buf, line_idx);
    }

    ui.painter().set(band, egui::Shape::Vec(bands));
    paint_fence_copy(ui, output, &line_refs, &fence_map, blocks);

    let table_resize = paint_table_grips(ui, clip, &frames);

    Painted {
        toggled,
        table_resize,
        open_wiki,
    }
}

/// What painting the blocks changed besides the buffer: a ticked checkbox and
/// a table that asked to be resized.
struct Painted {
    toggled: bool,
    table_resize: Option<(usize, usize, usize)>,
    /// A `[[note]]` the reader clicked, by name.
    open_wiki: Option<String>,
}

/// Where one painted table sits on screen: its first line, its shape and the
/// box from its first pipe to its last.
struct TableFrame {
    /// 0-based line of the header row.
    first: usize,
    rows: usize,
    columns: usize,
    rect: egui::Rect,
}

fn note_table(
    frames: &mut Vec<TableFrame>,
    output: &TextEditOutput,
    row: &egui::epaint::text::Row,
    lines: &[&str],
    line0: usize,
    top: f32,
    bottom: f32,
) {
    let pipes: Vec<f32> = row
        .glyphs
        .iter()
        .filter(|glyph| glyph.chr == '|')
        .map(|glyph| output.galley_pos.x + glyph.pos.x + glyph.advance_width * 0.5)
        .collect();
    let (Some(&left), Some(&right)) = (pipes.first(), pipes.last()) else {
        return;
    };
    let mut first = line0;
    while first > 0 && lines.get(first - 1).is_some_and(|line| is_table_row(line.trim())) {
        first -= 1;
    }
    let span = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
    if let Some(frame) = frames.iter_mut().find(|frame| frame.first == first) {
        frame.rect = frame.rect.union(span);
        return;
    }
    let rows = lines
        .iter()
        .skip(first)
        .take_while(|line| is_table_row(line.trim()))
        .filter(|line| !is_table_sep(line.trim()))
        .count();
    let columns = lines
        .get(line0)
        .map(|line| line.trim().matches('|').count().saturating_sub(1))
        .unwrap_or(0);
    if rows == 0 || columns == 0 {
        return;
    }
    frames.push(TableFrame {
        first,
        rows,
        columns,
        rect: span,
    });
}

/// A table grip mid-drag: the shape it started at and how far the pointer has
/// travelled since.
#[derive(Clone, Copy, Default)]
struct Grip {
    rows: usize,
    columns: usize,
    dx: f32,
    dy: f32,
}

/// The small grip at each table's bottom-right corner, Obsidian's table handle:
/// drag right for more columns, down for more rows, and the label shows the
/// shape the release will write. It is measured from the painted table on every
/// frame, so after a resize it sits on the new last cell by itself.
fn paint_table_grips(
    ui: &mut egui::Ui,
    clip: egui::Rect,
    frames: &[TableFrame],
) -> Option<(usize, usize, usize)> {
    let painter = ui.painter().with_clip_rect(clip);
    let mut resize = None;
    for frame in frames {
        let id = ui.id().with(("table", frame.first));
        let key = id.with("drag");

        // Obsidian's table controls sit on the edges and appear while the
        // pointer is around the table. Sticky for a moment, so moving off the
        // table onto its "+" bars does not make them vanish first.
        let hover_key = id.with("hover");
        let pointer = ui.input(|input| input.pointer.hover_pos());
        let inside = pointer.is_some_and(|pos| frame.rect.contains(pos));
        if inside {
            ui.data_mut(|data| data.insert_temp(hover_key, true));
        } else if pointer.is_none_or(|pos| !frame.rect.expand(40.0).contains(pos)) {
            ui.data_mut(|data| data.insert_temp(hover_key, false));
        }
        let near = inside || ui.data(|data| data.get_temp::<bool>(hover_key)).unwrap_or(false);
        let dragging = ui.data(|data| data.get_temp::<Grip>(key).is_some());
        if !near && !dragging {
            continue;
        }

        // "+" under the last row and beside the last column: Obsidian's quick
        // way to grow a table by one, without hunting for a cell first.
        if near {
            let row_bar = egui::Rect::from_min_size(
                egui::pos2(frame.rect.left(), frame.rect.bottom() + 1.0),
                egui::vec2(frame.rect.width().max(16.0), 8.0),
            );
            let column_bar = egui::Rect::from_min_size(
                egui::pos2(frame.rect.right() + 1.0, frame.rect.top()),
                egui::vec2(8.0, frame.rect.height().max(16.0)),
            );
            let add_row = ui.interact(row_bar, id.with("add-row"), Sense::click());
            let add_column = ui.interact(column_bar, id.with("add-column"), Sense::click());
            let row_hot = add_row.hovered();
            let column_hot = add_column.hovered();
            for (hot, bar) in [(row_hot, row_bar), (column_hot, column_bar)] {
                painter.rect_filled(
                    bar,
                    egui::Rounding::same(1.0),
                    if hot { theme::accent() } else { theme::line_soft() },
                );
                if hot {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }
            painter.text(
                row_bar.center(),
                Align2::CENTER_CENTER,
                "+",
                FontId::monospace(9.0),
                if row_hot { theme::text() } else { theme::text_dim() },
            );
            painter.text(
                column_bar.center(),
                Align2::CENTER_CENTER,
                "+",
                FontId::monospace(9.0),
                if column_hot { theme::text() } else { theme::text_dim() },
            );
            if add_row.clicked() {
                resize = Some((frame.first, frame.rows + 1, frame.columns));
            }
            if add_column.clicked() {
                resize = Some((frame.first, frame.rows, frame.columns + 1));
            }
        }

        // The drag grip rides the bottom-right corner, inside the border, so it
        // sits on the cell that grows.
        let size = 11.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(frame.rect.right() - size - 1.0, frame.rect.bottom() - size - 1.0),
            egui::vec2(size, size),
        );
        if rect.right() < clip.left() || rect.bottom() < clip.top() || rect.top() > clip.bottom() {
            continue;
        }
        let response = ui.interact(rect.expand(2.0), id.with("grip"), Sense::click_and_drag());
        let active = response.hovered() || response.dragged();
        if active {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
        }

        if response.drag_started() {
            ui.data_mut(|data| {
                data.insert_temp(
                    key,
                    Grip {
                        rows: frame.rows,
                        columns: frame.columns,
                        dx: 0.0,
                        dy: 0.0,
                    },
                )
            });
        }
        if response.dragged() {
            let delta = response.drag_delta();
            if let Some(mut grip) = ui.data(|data| data.get_temp::<Grip>(key)) {
                grip.dx += delta.x;
                grip.dy += delta.y;
                ui.data_mut(|data| data.insert_temp(key, grip));
                ui.ctx().request_repaint();
            }
        }

        let column = (frame.rect.width() / frame.columns.max(1) as f32).max(12.0);
        let line = (frame.rect.height() / frame.rows.max(1) as f32).max(10.0);
        let preview = ui.data(|data| data.get_temp::<Grip>(key)).map(|grip| {
            let rows = (grip.rows as f32 + (grip.dy / line).round()) as i64;
            let columns = (grip.columns as f32 + (grip.dx / column).round()) as i64;
            (rows.clamp(1, 40) as usize, columns.clamp(1, 12) as usize)
        });
        if response.drag_stopped() {
            if let Some((rows, columns)) = preview {
                if rows != frame.rows || columns != frame.columns {
                    resize = Some((frame.first, rows, columns));
                }
            }
            ui.data_mut(|data| data.remove_temp::<Grip>(key));
        }

        painter.rect_filled(
            rect,
            egui::Rounding::same(2.0),
            if active { theme::bg_active() } else { theme::bg_card() },
        );
        painter.rect_stroke(
            rect,
            egui::Rounding::same(2.0),
            Stroke::new(
                1.0,
                if active {
                    theme::accent()
                } else {
                    theme::line_soft()
                },
            ),
        );
        // Four dots, the grip's promise: pull it for more cells.
        let dot = if active { theme::accent() } else { theme::text_dim() };
        for x in [-2.6f32, 2.6] {
            for y in [-2.6f32, 2.6] {
                painter.circle_filled(rect.center() + egui::vec2(x, y), 1.15, dot);
            }
        }

        if let Some((rows, columns)) = preview {
            let galley = painter.layout_no_wrap(
                format!("{rows} x {columns}"),
                FontId::monospace(10.0),
                theme::text(),
            );
            // The label goes to the left, so it never runs off the right edge.
            let at = egui::pos2(
                (rect.left() - galley.size().x - 8.0).max(clip.left() + 1.0),
                rect.center().y - galley.size().y * 0.5,
            );
            let box_rect = egui::Rect::from_min_size(at, galley.size()).expand(4.0);
            painter.rect_filled(box_rect, egui::Rounding::same(2.0), theme::bg_card());
            painter.rect_stroke(
                box_rect,
                egui::Rounding::same(2.0),
                Stroke::new(1.0, theme::line_soft()),
            );
            painter.galley(at, galley, theme::text());
        }
    }
    resize
}

#[derive(Clone, Copy, Default)]
struct FenceLine {
    in_fence: bool,
    is_open: bool,
    is_close: bool,
}

fn fence_lines(lines: &[&str]) -> Vec<FenceLine> {
    let mut out = vec![FenceLine::default(); lines.len()];
    let mut in_fence = false;
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            if in_fence {
                out[i] = FenceLine { in_fence: true, is_open: false, is_close: true };
                in_fence = false;
            } else {
                out[i] = FenceLine { in_fence: true, is_open: true, is_close: false };
                in_fence = true;
            }
        } else if in_fence {
            out[i].in_fence = true;
        }
    }
    out
}

fn toggle_task_at_line(buf: &mut String, line_idx: usize) {
    let mut offset = 0usize;
    for (i, line) in buf.split('\n').enumerate() {
        let line_len = line.len();
        if i == line_idx {
            let trimmed = line.trim_start();
            let indent = line_len - trimmed.len();
            let bytes = trimmed.as_bytes();
            if bytes.len() >= 5 && matches!(bytes[0], b'-' | b'*' | b'+') && bytes[1] == b' ' && bytes[2] == b'[' && bytes[4] == b']' {
                let mark_idx = offset + indent + 3;
                let replacement = match bytes[3] {
                    b' ' => "x",
                    b'x' | b'X' => " ",
                    _ => return,
                };
                buf.replace_range(mark_idx..mark_idx + 1, replacement);
            }
            return;
        }
        offset += line_len + 1;
    }
}

/// Byte range of the code lines inside the fence opened at `open_idx`.
/// An unclosed fence runs to the end of the buffer.
fn fence_code_range(lines: &[&str], fence_map: &[FenceLine], open_idx: usize) -> std::ops::Range<usize> {
    let mut j = open_idx + 1;
    while j < lines.len() {
        if fence_map[j].is_close {
            return (open_idx + 1)..j;
        }
        j += 1;
    }
    (open_idx + 1)..lines.len()
}

/// A small `copy` / `copied` badge in the top-right of a fenced block.
///
/// It is painted instead of added as a widget so it never nudges the text
/// layout, it stays inside the visible editor, and its label never carries the
/// language tag — the language shows on the fence line by itself.
fn paint_fence_copy(
    ui: &mut egui::Ui,
    output: &TextEditOutput,
    lines: &[&str],
    fence_map: &[FenceLine],
    blocks: &[ui_blocks::Rendered],
) {
    let rows = &output.galley.rows;
    let clip = ui.clip_rect().intersect(output.text_clip_rect);
    let painter = ui.painter().with_clip_rect(clip);

    let mut i = 0usize;
    while i < lines.len() {
        if !fence_map[i].is_open {
            i += 1;
            continue;
        }
        let open_idx = i;
        let code_range = fence_code_range(lines, fence_map, open_idx);
        let code: String = lines[code_range.clone()].join("\n");
        i = code_range.end;

        // A fence that is drawn full-size needs no copy badge on top of it.
        if blocks.iter().any(|b| open_idx >= b.first && open_idx <= b.last) {
            continue;
        }

        let Some(row) = line_first_row(rows, open_idx).and_then(|ri| rows.get(ri)) else {
            continue;
        };

        let top = output.galley_pos.y + row.rect.top() + 1.0;
        let right = clip.right() - 8.0;
        let badge = egui::Rect::from_min_size(
            egui::pos2(right - 46.0, top),
            egui::vec2(46.0, 16.0),
        )
        .intersect(clip);
        if badge.width() < 24.0 || badge.height() < 10.0 {
            continue;
        }

        let id = ui.id().with(("fence-copy", open_idx));
        let copied_at: Option<f64> = ui.data(|d| d.get_temp(id));
        let now = ui.input(|inp| inp.time);
        let copied = copied_at.is_some_and(|t| now - t < 1.5);
        let label = if copied { "copied" } else { "copy" };

        painter.rect_filled(badge, theme::radius_control(), theme::bg_control());
        painter.rect_stroke(badge, theme::radius_sm(), Stroke::new(1.0, theme::line_soft()));
        painter.text(
            badge.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::monospace(9.0),
            theme::text_dim(),
        );

        let resp = ui.interact(badge, id, Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            ui.output_mut(|o| o.copied_text = code);
            ui.data_mut(|d| d.insert_temp(id, now));
        }
    }
}

fn line_first_row(rows: &[egui::epaint::text::Row], target_line0: usize) -> Option<usize> {
    row_line_map(rows).iter().position(|r| r.line0 == target_line0)
}

/// Hit areas for links on one row. A web link opens in the system browser; a
/// `[[note]]` click is returned, so the note can open its target.
fn paint_link_hits(ui: &mut egui::Ui, output: &TextEditOutput, row: &egui::epaint::text::Row, text: &str, line: usize, _top: f32) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut wiki: Option<String> = None;
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '[' && i + 1 < chars.len() && chars[i + 1] != '[' {
            if let Some((_label_end, url_end, url)) = parse_md_link_chars(&chars, i) {
                let rect = chars_rect(output, row, i, url_end + 1);
                let resp = ui.interact(rect, ui.id().with(("mdlink", line, i, &url)), Sense::click());
                if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
                if resp.clicked() {
                    if let Some(url) = normalize_link_url(&url) {
                        ui.ctx().open_url(OpenUrl::new_tab(url));
                    }
                }
                i = url_end + 1;
                continue;
            }
        }
        if chars[i] == '[' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some((end, target)) = parse_wiki_chars(&chars, i) {
                let rect = chars_rect(output, row, i, end + 1);
                let resp = ui.interact(rect, ui.id().with(("wikilink", line, i, &target)), Sense::click());
                if resp.hovered() { ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
                let resp = resp.on_hover_text(format!("wiki: {target}"));
                if resp.clicked() && wiki.is_none() {
                    // `[[Note|alias]]` and `[[Note#heading]]` both name `Note`.
                    let name = target
                        .split(|ch: char| ch == '|' || ch == '#')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !name.is_empty() {
                        wiki = Some(name);
                    }
                }
                i = end + 1;
                continue;
            }
        }
        i += 1;
    }
    wiki
}

fn parse_md_link_chars(chars: &[char], start: usize) -> Option<(usize, usize, String)> {
    if *chars.get(start)? != '[' { return None; }
    let mut i = start + 1;
    while i < chars.len() && chars[i] != ']' { i += 1; }
    if i >= chars.len() || i == start + 1 { return None; }
    let label_end = i;
    i += 1;
    if *chars.get(i)? != '(' { return None; }
    i += 1;
    let url_start = i;
    while i < chars.len() && chars[i] != ')' { i += 1; }
    if i >= chars.len() { return None; }
    let url: String = chars[url_start..i].iter().collect();
    if url.trim().is_empty() { return None; }
    Some((label_end, i, url))
}

fn parse_wiki_chars(chars: &[char], start: usize) -> Option<(usize, String)> {
    if chars.get(start..start+2)? != ['[','['] { return None; }
    let mut i = start + 2;
    while i + 1 < chars.len() && !(chars[i] == ']' && chars[i+1] == ']') { i += 1; }
    if i + 1 >= chars.len() { return None; }
    let target: String = chars[start+2..i].iter().collect();
    if target.trim().is_empty() { return None; }
    Some((i+1, target))
}

fn chars_rect(output: &TextEditOutput, row: &egui::epaint::text::Row, start: usize, end: usize) -> egui::Rect {
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    for (gi, g) in row.glyphs.iter().enumerate() {
        if gi >= start && gi < end {
            let x = output.galley_pos.x + g.pos.x;
            min_x = min_x.min(x);
            max_x = max_x.max(x + g.advance_width);
        }
    }
    if !min_x.is_finite() {
        let x = output.galley_pos.x + row.rect.left();
        min_x = x; max_x = x + 10.0;
    }
    egui::Rect::from_min_max(
        egui::pos2(min_x, output.galley_pos.y + row.rect.top()),
        egui::pos2(max_x, output.galley_pos.y + row.rect.bottom()),
    )
}

fn normalize_link_url(url: &str) -> Option<String> {
    let u = url.trim();
    if u.starts_with("http://") || u.starts_with("https://") || u.starts_with("mailto:") {
        Some(u.to_string())
    } else if u.starts_with("www.") {
        Some(format!("https://{u}"))
    } else {
        None
    }
}

fn paint_table_row(ui: &egui::Ui, output: &TextEditOutput, row: &egui::epaint::text::Row, lines: &[&str], line_idx: usize, top: f32, bottom: f32) {
    let painter = ui.painter();
    let stroke = Stroke::new(1.0, theme::line_soft());
    let pipe_x: Vec<f32> = row.glyphs.iter()
        .filter(|g| g.chr == '|')
        .map(|g| output.galley_pos.x + g.pos.x + g.advance_width * 0.5)
        .collect();
    let (Some(&first), Some(&last)) = (pipe_x.first(), pipe_x.last()) else {
        return;
    };
    if is_table_sep(lines[line_idx].trim()) {
        let y = (top + bottom) * 0.5;
        painter.line_segment([egui::pos2(first, y), egui::pos2(last, y)], stroke);
        return;
    }
    for x in &pipe_x {
        painter.line_segment([egui::pos2(*x, top + 1.0), egui::pos2(*x, bottom - 1.0)], stroke);
    }
    // Bottom rule spans the table only, not the whole editor width.
    painter.line_segment([egui::pos2(first, bottom), egui::pos2(last, bottom)], stroke);
    // The header row (the line above is the separator) gets a top rule too.
    if lines.get(line_idx + 1).is_some_and(|next| is_table_sep(next.trim())) {
        painter.line_segment([egui::pos2(first, top), egui::pos2(last, top)], stroke);
    }
}

fn table_col_widths(lines: &[&str]) -> Vec<usize> {
    let mut widths: Vec<usize> = Vec::new();
    for l in lines {
        let cells: Vec<&str> = l.trim().trim_matches('|').split('|').collect();
        for (i, c) in cells.iter().enumerate() {
            let len = c.chars().count();
            if i >= widths.len() { widths.push(len); } else { widths[i] = widths[i].max(len); }
        }
    }
    widths
}

/// Basic syntax highlighting for fenced code blocks: keywords, types, strings,
/// comments and numbers. Language-agnostic but tuned for Rust-like code.
fn highlight_code(job: &mut LayoutJob, line: &str, code: &FontId, bg: Color32, _wrap_width: f32) {
    if line.is_empty() {
        return;
    }
    let keywords: &[&str] = &[
        "fn", "let", "mut", "const", "static", "if", "else", "match", "loop", "while",
        "for", "in", "break", "continue", "return", "struct", "enum", "impl", "trait",
        "use", "mod", "pub", "crate", "self", "super", "where", "as", "box", "dyn",
        "extern", "move", "ref", "unsafe", "async", "await", "true", "false",
    ];
    let types: &[&str] = &[
        "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128",
        "usize", "f32", "f64", "bool", "char", "str", "String", "Vec", "Option", "Result",
        "Some", "None", "Ok", "Err",
    ];
    let violet = theme::math();
    let mut index = 0;
    while index < line.len() {
        let rest = &line[index..];
        if rest.starts_with("//") && !line[..index].ends_with(':') {
            job.append(rest, 0.0, format_bg(code, theme::text_faint(), bg));
            return;
        }
        if rest.starts_with('"') {
            let mut end = index + 1;
            while end < line.len() {
                let ch = line[end..].chars().next().unwrap();
                end += ch.len_utf8();
                if ch == '\\' {
                    // Keep the escaped character inside the string.
                    if let Some(escaped) = line[end..].chars().next() {
                        end += escaped.len_utf8();
                    }
                    continue;
                }
                if ch == '"' { break; }
            }
            job.append(&line[index..end], 0.0, format_bg(code, theme::ok(), bg));
            index = end;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        if ch.is_ascii_alphabetic() || ch == '_' {
            let mut end = index + ch.len_utf8();
            while end < line.len() {
                let c = line[end..].chars().next().unwrap();
                if c.is_ascii_alphanumeric() || c == '_' { end += c.len_utf8(); } else { break; }
            }
            let word = &line[index..end];
            let color = if keywords.contains(&word) { theme::accent() } else if types.contains(&word) { violet } else { theme::text_dim() };
            job.append(word, 0.0, format_bg(code, color, bg));
            index = end;
            continue;
        }
        if ch.is_ascii_digit() {
            let mut end = index + ch.len_utf8();
            while end < line.len() {
                let c = line[end..].chars().next().unwrap();
                if c.is_ascii_digit() { end += c.len_utf8(); } else { break; }
            }
            job.append(&line[index..end], 0.0, format_bg(code, theme::warn(), bg));
            index = end;
            continue;
        }
        job.append(&line[index..index + ch.len_utf8()], 0.0, format_bg(code, theme::text_dim(), bg));
        index += ch.len_utf8();
    }
}

fn cursor_line_col(buf: &str, output: &TextEditOutput) -> Option<(usize, usize)> {
    let range = output.cursor_range?;
    let index = range.primary.ccursor.index.min(buf.chars().count());

    let mut line = 1usize;
    let mut column = 1usize;
    for ch in buf.chars().take(index) {
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    Some((line, column))
}

fn paint_gutter(
    ui: &egui::Ui,
    output: &TextEditOutput,
    gutter_left: f32,
    active_line: usize,
    blocks: &[ui_blocks::Rendered],
) {
    let left = output.galley_pos.x;
    // Paint the whole reserved gutter column, not a band shifted into it, so
    // the numbers line up with the card edge at every scroll offset.
    let clip = egui::Rect::from_min_max(
        egui::pos2(gutter_left, output.galley_pos.y - 6.0),
        egui::pos2(
            left - 4.0,
            output.galley_pos.y + output.galley.rect.height() + 6.0,
        ),
    )
    .intersect(ui.clip_rect())
    .intersect(egui::Rect::from_min_max(
        egui::pos2(f32::NEG_INFINITY, output.text_clip_rect.top()),
        egui::pos2(f32::INFINITY, output.text_clip_rect.bottom()),
    ));

    if clip.width() <= 0.0 || clip.height() <= 0.0 {
        return;
    }

    let painter = ui.painter().with_clip_rect(clip);

    // Gutter band and the hairline that divides it from the text.
    painter.rect_filled(clip, egui::Rounding::ZERO, theme::bg_panel());
    painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(left - 1.0, clip.top()),
            egui::pos2(left, clip.bottom()),
        ),
        egui::Rounding::ZERO,
        theme::line_soft(),
    );

    let number_font = FontId::monospace(10.5 * theme::mono_size() / theme::MONO_SIZE);
    let row_map = row_line_map(&output.galley.rows);

    for (ri, row) in output.galley.rows.iter().enumerate() {
        let row_line = &row_map[ri];
        // One number per buffer line, painted on its first row only — wrapped
        // continuation rows must not shift the numbering.
        if !row_line.first {
            continue;
        }
        // A drawn block (picture, table, diagram) collapses to one tall row.
        // It still gets the number of its first line, at the top of that row.
        let block = blocks
            .iter()
            .find(|block| row_line.line0 >= block.first && row_line.line0 <= block.last);
        if let Some(block) = block {
            if row_line.line0 != block.last {
                continue;
            }
            let number = block.first + 1;
            let color = if number == active_line {
                theme::text()
            } else {
                theme::gutter()
            };
            painter.text(
                egui::pos2(left - 8.0, output.galley_pos.y + row.rect.top() + 2.0),
                Align2::RIGHT_TOP,
                number.to_string(),
                number_font.clone(),
                color,
            );
            continue;
        }
        let number = row_line.line0 + 1;
        let color = if number == active_line {
            theme::text()
        } else {
            theme::gutter()
        };
        // An empty document's row has no glyphs and so no height; it still
        // deserves its number, centred on a nominal line.
        let height = if row.rect.height() > 0.0 {
            row.rect.height()
        } else {
            15.0
        };
        painter.text(
            egui::pos2(
                left - 8.0,
                output.galley_pos.y + row.rect.top() + (height - 10.5) * 0.5,
            ),
            Align2::RIGHT_TOP,
            number.to_string(),
            number_font.clone(),
            color,
        );
    }

    // Defensive: a galley with no rows at all still numbers its first line.
    if output.galley.rows.is_empty() {
        painter.text(
            egui::pos2(left - 8.0, output.galley_pos.y),
            Align2::RIGHT_TOP,
            "1",
            number_font,
            if active_line == 1 {
                theme::text()
            } else {
                theme::gutter()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One section's text, with a ligature glyph turned back into the
    /// sequence it stands for and the zero-width padding dropped.
    fn source_of(text: &str) -> String {
        let mut out = String::new();
        for ch in text.chars() {
            if ch == '\u{200b}' {
                continue;
            }
            match crate::ligatures_data::LIGATURES
                .iter()
                .find(|(_, glyph)| *glyph == ch)
            {
                Some((sequence, _)) => out.push_str(sequence),
                None => out.push(ch),
            }
        }
        out
    }

    fn flattened(job: &LayoutJob) -> String {
        job.sections
            .iter()
            .map(|section| source_of(&job.text[section.byte_range.clone()]))
            .collect()
    }

    #[test]
    fn a_callout_head_reads_its_type_and_title() {
        let line = "> [!note] Getting there";
        let (color, marker_end) = callout_head(line).expect("a callout");
        assert_eq!(color, theme::accent());
        assert_eq!(&line[..marker_end], "> [!note]");
        assert_eq!(callout_head("> [!danger] Stop").expect("a callout").0, theme::danger());
        assert!(callout_head("> plain quote").is_none());
    }

    #[test]
    fn a_callout_ends_at_the_first_line_that_is_not_a_quote() {
        let lines = ["> [!tip] Hi", "> body", "", "after", "> other quote"];
        let colors = callout_lines(&lines);
        assert_eq!(colors[0], Some(theme::ok()));
        assert_eq!(colors[1], Some(theme::ok()));
        assert_eq!(colors[2], None);
        assert_eq!(colors[3], None);
        assert_eq!(colors[4], None);
    }

    #[test]
    fn inline_math_reads_in_the_math_colour() {
        let job = markdown_job("a $x^2$ and `code`", 900.0, 99);
        assert_eq!(section(&job, "x^2").color, theme::math());
        assert!(section(&job, "$").font_id.size < 1.0, "the dollars hide");
    }

    #[test]
    fn find_marks_every_match_without_changing_the_text() {
        let text = "# Note\n\nthe cat sat on the cat mat\n";
        let job = styled_job(
            text,
            600.0,
            1,
            Metrics::note_font(),
            &[],
            Find {
                query: "cat",
                current: Some(12),
            },
        );

        assert_eq!(flattened(&job), text, "the buffer text is untouched");
        let marked: Vec<&str> = job
            .sections
            .iter()
            .filter(|section| section.format.background != Color32::TRANSPARENT)
            .map(|section| &job.text[section.byte_range.clone()])
            .collect();
        assert_eq!(marked, vec!["cat", "cat"]);
        assert_eq!(find_matches(text, "CAT").len(), 2, "case-insensitive");
        assert!(find_matches(text, "").is_empty());
    }

    #[test]
    fn a_drawn_block_keeps_its_text_and_reserves_height() {
        let blocks = vec![ui_blocks::Rendered {
            first: 2,
            last: 4,
            height: 180.0,
            kind: ui_blocks::Kind::Mermaid("graph TD\nA --> B".to_string()),
        }];
        let text = "a\n\n```mermaid\ngraph TD\nA --> B\n```\nb\n";
        let job = styled_job(text, 600.0, 1, Metrics::note_font(), &blocks, Find::default());

        // The characters stay put, so the buffer and the cursor mapping do too.
        assert_eq!(flattened(&job), text);
        // The block's last line carries the reserved height.
        assert!(job
            .sections
            .iter()
            .any(|section| section.format.line_height == Some(180.0)));
        // And the code itself is invisible while it is drawn.
        assert!(job.sections.iter().any(|section| {
            job.text[section.byte_range.clone()].contains("graph TD")
                && section.format.color == Color32::TRANSPARENT
        }));

        // The reserved height really reaches the laid-out rows.
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let galley = ctx.fonts(|fonts| fonts.layout_job(job));
        let tallest = galley
            .rows
            .iter()
            .map(|row| row.rect.height())
            .fold(0.0f32, f32::max);
        assert!(tallest >= 170.0, "reserved row height was {tallest}");
    }

    fn section_texts(job: &LayoutJob) -> Vec<String> {
        job.sections
            .iter()
            .map(|section| source_of(&job.text[section.byte_range.clone()]))
            .collect()
    }

    fn section<'a>(job: &'a LayoutJob, text: &str) -> &'a TextFormat {
        let position = section_texts(job)
            .iter()
            .position(|candidate| *candidate == text)
            .unwrap_or_else(|| panic!("no section {text:?} in {:?}", section_texts(job)));
        &job.sections[position].format
    }

    fn headless(mut frame: impl FnMut(&egui::Context)) {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        for _ in 0..2 {
            let _ = ctx.run(egui::RawInput::default(), &mut frame);
        }
    }

    fn all_shapes(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for inner in shapes {
                    all_shapes(inner, out);
                }
            }
            other => out.push(other.clone()),
        }
    }

    /// Run the real editor over `text` and return every painted shape, plus the
    /// buffer it edited. `click` is an optional point to press and release on
    /// in the second frame.
    fn editor_shapes(
        text: &str,
        id: egui::Id,
        active_line: usize,
        caret: Option<usize>,
        click: Option<egui::Pos2>,
    ) -> Vec<egui::Shape> {
        let mut buf = text.to_string();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut shapes: Vec<egui::Shape> = Vec::new();
        for frame in 0..4 {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 500.0),
                )),
                ..Default::default()
            };
            if frame == 1 {
                if let Some(point) = click {
                    input.events.push(egui::Event::PointerMoved(point));
                    input.events.push(egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    });
                }
            }
            if frame == 2 {
                if let Some(point) = click {
                    input.events.push(egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: Default::default(),
                    });
                }
            }
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    if frame == 1 {
                        if let Some(at) = caret {
                            put_caret(ctx, id, at);
                        }
                    }
                    let _ = editor(
                        ui,
                        id,
                        &mut buf,
                        true,
                        1,
                        active_line,
                        std::path::Path::new("."),
                        Find::default(),
                    );
                });
            });
            let mut flat = Vec::new();
            for clipped in &out.shapes {
                all_shapes(&clipped.shape, &mut flat);
            }
            shapes = flat;
        }
        shapes
    }

    fn text_shapes(shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
        let mut out = Vec::new();
        for shape in shapes {
            if let egui::Shape::Text(t) = shape {
                out.push((
                    t.galley.text().to_string(),
                    egui::Rect::from_min_size(t.pos, t.galley.size()),
                ));
            }
        }
        out
    }

    fn caret_lines(shapes: &[egui::Shape]) -> Vec<[egui::Pos2; 2]> {
        let mut out = Vec::new();
        for shape in shapes {
            if let egui::Shape::LineSegment { points, stroke } = shape {
                if matches!(stroke.color, egui::epaint::ColorMode::Solid(color) if color == theme::accent())
                {
                    out.push(*points);
                }
            }
        }
        out
    }

    /// Font of the painted word `text`, if it is drawn at all.
    fn painted_font(shapes: &[egui::Shape], text: &str) -> Option<egui::FontId> {
        for shape in shapes {
            if let egui::Shape::Text(t) = shape {
                for section in &t.galley.job.sections {
                    if &t.galley.text()[section.byte_range.clone()] == text {
                        return Some(section.format.font_id.clone());
                    }
                }
            }
        }
        None
    }

    #[test]
    fn a_cell_the_caret_is_not_in_draws_its_marks() {
        let text = "| head | b |\n| --- | --- |\n| **bold** | *it* |\n";
        // Caret in the header, so the body cells are drawn formatted.
        let shapes = editor_shapes(text, egui::Id::new("table-marks"), 1, Some(2), None);
        let drawn: Vec<String> = text_shapes(&shapes)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        // Every char stays in the galley; only the marks take no room.
        assert!(
            drawn.iter().any(|t| t == "**bold**"),
            "the cell keeps its chars: {drawn:?}"
        );
        assert_eq!(
            painted_font(&shapes, "**").map(|font| font.size < 1.0),
            Some(true),
            "the marks are invisible while the caret is elsewhere"
        );
        assert_eq!(
            painted_font(&shapes, "bold").map(|font| font.family),
            Some(theme::bold_family()),
            "the cell is painted bold: {drawn:?}"
        );
        assert_eq!(
            painted_font(&shapes, "it").map(|font| font.family),
            Some(theme::italic_family()),
            "the cell is painted italic: {drawn:?}"
        );
    }

    #[test]
    fn no_table_row_is_bold_without_its_own_marks() {
        // The header row used to be forced bold, which hid every mark in it.
        let text = "| plain | *it* |\n| --- | --- |\n| **bold** | two |\n";
        let shapes = editor_shapes(text, egui::Id::new("table-head"), 1, None, None);
        assert_eq!(
            painted_font(&shapes, "plain").map(|font| font.family),
            Some(egui::FontFamily::Monospace),
            "a header cell without marks is not bold"
        );
        assert_eq!(
            painted_font(&shapes, "it").map(|font| font.family),
            Some(theme::italic_family()),
            "a header cell with `*it*` is italic"
        );
    }

    #[test]
    fn a_caret_shows_at_every_spot_inside_a_cell() {
        let text = "| head | b |\n| --- | --- |\n| bold | two |\n";
        let line3: String = text.split('\n').nth(2).unwrap().to_string();
        let start = text[..text.find("| bold").unwrap()].chars().count();
        let count = line3.chars().count();
        for offset in 1..count {
            let shapes = editor_shapes(
                text,
                egui::Id::new("table-caret-spots"),
                3,
                Some(start + offset),
                None,
            );
            assert_eq!(
                caret_lines(&shapes).len(),
                1,
                "offset {offset} of {count} shows a caret"
            );
        }
    }

    #[test]
    fn a_click_in_a_cell_draws_the_caret_there() {
        let text = "| head | b |\n| --- | --- |\n| bold | two |\n";
        let first = editor_shapes(text, egui::Id::new("table-click"), 1, None, None);
        let cell = text_shapes(&first)
            .into_iter()
            .find(|(t, _)| t == "two")
            .expect("the last cell")
            .1;
        let shapes = editor_shapes(
            text,
            egui::Id::new("table-click"),
            3,
            None,
            Some(cell.center()),
        );
        let carets = caret_lines(&shapes);
        eprintln!("carets: {carets:?} cell: {cell:?}");
        assert!(
            carets.iter().any(|points| points[0].x >= cell.left() - 1.0
                && points[0].x <= cell.right() + 8.0
                && points[0].y >= cell.top() - 2.0
                && points[0].y <= cell.bottom() + 2.0),
            "a caret is drawn in the clicked cell: {carets:?}"
        );
    }

    #[test]
    fn styling_preserves_every_character() {
        let sample = "# Title\n\n- [ ] task one\n- [x] done task\n- bullet with **bold**, *italic*, ~~gone~~ and `code`\n> a quote\n1. ordered\n```\nlet x = 1;\n```\nplain [[Wiki Link]] and [site](https://example.com) ![pic](a.png)";
        let job = markdown_job(sample, 900.0, 1);
        assert_eq!(flattened(&job), sample);
    }

    #[test]
    fn unfinished_markers_do_not_loop() {
        for sample in [
            "** ``` [[ `",
            "**** __ __ ~~~ [[[[ ]( ) ![",
            "a * b _ c ~ d [ e ! f",
            "* at the start of the line",
            "12. numbered list",
            "a [link]( http://x ) with spaces",
            "![img](/p) inline",
        ] {
            let job = markdown_job(sample, 900.0, 1);
            assert_eq!(flattened(&job), sample);
        }
    }

    #[test]
    fn heading_levels_stop_at_six_and_need_a_space() {
        assert_eq!(heading_level("# one"), Some(1));
        assert_eq!(heading_level("### three"), Some(3));
        assert_eq!(heading_level("#hashtag"), None);
        assert_eq!(heading_level("####### seven"), None);
    }

    #[test]
    fn task_lines_are_recognised() {
        assert_eq!(task_state("- [ ] todo"), Some(false));
        assert_eq!(task_state("- [x] done"), Some(true));
        assert_eq!(task_state("- plain"), None);
    }

    #[test]
    fn ticking_a_task_rewrites_only_the_marker() {
        let mut buf = "intro\n  - [ ] indented task\n* [x] finished\n".to_string();
        toggle_task_at_line(&mut buf, 1);
        assert_eq!(buf, "intro\n  - [x] indented task\n* [x] finished\n");
        toggle_task_at_line(&mut buf, 2);
        assert_eq!(buf, "intro\n  - [x] indented task\n* [ ] finished\n");
        // A non-task line is left exactly as it was.
        toggle_task_at_line(&mut buf, 0);
        assert_eq!(buf, "intro\n  - [x] indented task\n* [ ] finished\n");
    }

    #[test]
    fn markers_are_hidden_off_the_cursor_line() {
        let job = markdown_job("## Title\n- [ ] task\nplain **bold**", 900.0, 99);
        assert_eq!(section_texts(&job)[0], "## ");
        assert_eq!(section(&job, "## ").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "- ").color, Color32::TRANSPARENT);
        // The box keeps the bullet slot; `[ ] ` takes no width so the task text
        // starts in the same column as bullet text, right after the box.
        assert_eq!(section(&job, "[ ] ").color, Color32::TRANSPARENT);
        assert!(section(&job, "[ ] ").font_id.size < 1.0);
        assert_eq!(section(&job, "**").color, Color32::TRANSPARENT);
    }

    #[test]
    fn task_markers_stay_hidden_on_the_cursor_line() {
        // A checklist must not turn back into `- [ ]` when you click it.
        let job = markdown_job("- [ ] task", 900.0, 1);
        assert_eq!(section_texts(&job)[0], "- ");
        assert_eq!(section(&job, "- ").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "[ ] ").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "[ ] ").font_id.size, 0.1);
    }

    #[test]
    fn markers_are_visible_on_the_cursor_line() {
        let job = markdown_job("## Title", 900.0, 1);
        assert_eq!(section_texts(&job)[0], "## ");
        assert_eq!(section(&job, "## ").color, theme::gutter());

        let job = markdown_job("a **b** c", 900.0, 1);
        assert_eq!(section(&job, "**").color, theme::gutter());

        let job = markdown_job("> quote", 900.0, 1);
        assert_eq!(section(&job, "> ").color, theme::gutter());
    }

    #[test]
    fn headings_style_inline_markdown() {
        let job = markdown_job(
            "## **Bold** and *italic* and `code` and [[Wiki]]",
            900.0,
            99,
        );
        assert_eq!(section(&job, "Bold").font_id.family, theme::bold_family());
        assert_eq!(section(&job, "Bold").font_id.size, 16.0);
        assert_eq!(section(&job, "italic").font_id.family, theme::italic_family());
        assert_eq!(section(&job, "code").font_id, FontId::monospace(15.0));
        assert_eq!(section(&job, "Wiki").font_id.family, theme::bold_family());
        assert_eq!(section(&job, "## ").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "**").color, Color32::TRANSPARENT);

        // The caret line shows the marks dimmed, as on a body line.
        let editing = markdown_job("##  **Bold**", 900.0, 1);
        assert_eq!(section(&editing, "**").color, theme::gutter());
        assert_eq!(section(&editing, "Bold").font_id, theme::bold(16.0));
    }

    #[test]
    fn bold_italic_and_strike_use_real_faces() {
        let job = markdown_job("a **b** c *d* e ~~f~~ g", 900.0, 99);
        assert_eq!(section(&job, "b").font_id, theme::bold(theme::mono_size()));
        assert_eq!(section(&job, "d").font_id, theme::italic(theme::mono_size()));
        assert_eq!(section(&job, "f").strikethrough, Stroke::new(1.0, theme::text()));
        assert_eq!(section(&job, "**").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "*").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "~~").color, Color32::TRANSPARENT);
    }

    #[test]
    fn underscores_inside_words_are_not_emphasis() {
        let job = markdown_job("some_variable_name", 900.0, 99);
        assert_eq!(flattened(&job), "some_variable_name");
        assert!(
            job.sections
                .iter()
                .all(|section| section.format.font_id != theme::italic(theme::mono_size())),
            "intra-word underscores must stay plain"
        );
    }

    #[test]
    fn links_and_images_hide_their_destination() {
        let job = markdown_job("see [site](https://example.com) and ![pic](a.png)", 900.0, 99);
        assert_eq!(section(&job, "site").color, theme::accent());
        assert_eq!(section(&job, "](https://example.com)").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "pic").font_id, theme::italic(theme::mono_size()));
        assert_eq!(section(&job, "](a.png)").color, Color32::TRANSPARENT);
        // links can contain spaces in the destination.
        let job = markdown_job("a [link]( http://x ) with spaces", 900.0, 99);
        assert_eq!(section(&job, "link").color, theme::accent());
        assert_eq!(section(&job, "]( http://x )").color, Color32::TRANSPARENT);
    }

    #[test]
    fn quotes_and_rules_keep_their_slot_but_hide_the_text() {
        let job = markdown_job("> quoted\n---", 900.0, 99);
        assert_eq!(section(&job, "> ").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "> ").font_id.size, theme::mono_size());
        assert_eq!(section(&job, "---").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, "---").font_id.size, theme::mono_size());
    }

    #[test]
    fn the_widget_receives_the_styled_galley() {
        let mut buf = "## Big\n- [ ] task **bold** *ital* [link](http://x)".to_string();
        let mut galley = None;
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                    ui.fonts(|fonts| fonts.layout_job(markdown_job(text, wrap, 99)))
                };
                let output = egui::TextEdit::multiline(&mut buf)
                    .id(egui::Id::new("galley-test"))
                    .frame(false)
                    .desired_width(600.0)
                    .desired_rows(6)
                    .layouter(&mut layouter)
                    .show(ui);
                galley = Some((*output.galley.job).clone());
            });
        });
        let job = galley.expect("galley");
        let heading = job
            .sections
            .iter()
            .find(|section| &job.text[section.byte_range.clone()] == "Big")
            .expect("heading run");
        assert_eq!(heading.format.font_id.size, 16.0);
        let bold = job
            .sections
            .iter()
            .find(|section| &job.text[section.byte_range.clone()] == "bold")
            .expect("bold run");
        assert_eq!(bold.format.font_id, theme::bold(theme::mono_size()));
        let italic = job
            .sections
            .iter()
            .find(|section| &job.text[section.byte_range.clone()] == "ital")
            .expect("italic run");
        assert_eq!(italic.format.font_id, theme::italic(theme::mono_size()));
    }

    #[test]
    fn task_checkbox_slot_matches_the_glyph_position() {
        let mut buf = "  - [ ] indented task".to_string();
        let mut position = None;
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                    ui.fonts(|fonts| fonts.layout_job(markdown_job(text, wrap, 99)))
                };
                let output = egui::TextEdit::multiline(&mut buf)
                    .id(egui::Id::new("checkbox-test"))
                    .frame(false)
                    .desired_width(600.0)
                    .desired_rows(3)
                    .layouter(&mut layouter)
                    .show(ui);
                position = output
                    .galley
                    .rows
                    .first()
                    .and_then(|row| row.glyphs.iter().find(|glyph| glyph.chr == '['))
                    .map(|glyph| glyph.pos.x);
            });
        });
        let x = position.expect("checkbox glyph");
        assert!(
            x > 8.0,
            "the '[' after two indent columns should sit right of the margin, got {x}"
        );
    }

    #[test]
    fn editor_lays_out_a_mixed_document_in_a_headless_frame() {
        let mut buf = "# Heading\n\n- [ ] task with **bold** and `code`\n- [x] finished\n\n> quote\n\n---\n\nplain [[Wiki Link]] and *italic*\n\n```svg\n<svg viewBox=\"0 0 10 10\"><rect width=\"10\" height=\"10\" fill=\"#61afef\"/></svg>\n```\n".to_string();
        let original = buf.clone();

        let mut last = None;
        let mut uploaded = false;
        let ctx = egui::Context::default();
        theme::install(&ctx);
        for _ in 0..2 {
            let mut result = None;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    result = Some(markdown_editor_scrolling(
                        ui,
                        egui::Id::new("headless-editor"),
                        &mut buf,
                        3,
                        std::path::Path::new("/tmp"),
                        Find::default(),
                    ));
                });
            });
            uploaded |= !output.textures_delta.set.is_empty();
            last = result;
        }

        assert_eq!(buf, original, "the layouter must not edit the buffer");
        assert!(
            uploaded,
            "the svg fence is drawn inline, not listed as source"
        );
        let result = last.expect("editor ran");
        assert_eq!(result.line, 3);
        assert_eq!(result.column, 1);
        assert!(!result.changed);
    }
    #[test]
    fn tables_keep_text_and_style_pipe_rows() {
        let sample = "| Feature | Value |
| --- | --- |
| `# Heading` | **bold** |
| plain | text |
";
        let job = markdown_job(sample, 900.0, 99);
        assert_eq!(flattened(&job), sample);
        let kinds = table_kinds(sample);
        assert_eq!(kinds, vec![TableKind::Header, TableKind::Sep, TableKind::Body, TableKind::Body, TableKind::None]);
        assert_eq!(section(&job, "|").color, Color32::TRANSPARENT);
        assert_eq!(section(&job, " --- ").color, Color32::TRANSPARENT);
        // header uses bold face
        assert_eq!(section(&job, " Feature ").font_id, theme::bold(theme::mono_size()));
        // inline code inside a cell stays styled
        assert_eq!(section(&job, "# Heading").color, theme::accent_soft());

        let wide = "| Feature       | How it renders (caret elsewhere)      | How it renders (caret on line) |
| ------------- | ------------------------------------- | ------------------------------ |
| `# Heading`   | `#` dimmed, text full size            | `#` brighter, text full size   |
| `- bullet`    | `-` dimmed                            | `-` brighter                   |
";
        let kinds = table_kinds(wide);
        assert_eq!(kinds[0], TableKind::Header);
        assert_eq!(kinds[1], TableKind::Sep);
        assert_eq!(kinds[2], TableKind::Body);
        assert_eq!(flattened(&markdown_job(wide, 900.0, 99)), wide);
    }

    #[test]
    fn table_columns_align_in_the_galley() {
        let text = "| a | long value |
| --- | --- |
| x | b |
";
        let mut buf = text.to_string();
        let mut pipe_xs: Vec<Vec<f32>> = Vec::new();
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                    ui.fonts(|fonts| fonts.layout_job(markdown_job(text, wrap, 99)))
                };
                let out = egui::TextEdit::multiline(&mut buf)
                    .id(egui::Id::new("table-align"))
                    .frame(false)
                    .desired_width(800.0)
                    .desired_rows(4)
                    .layouter(&mut layouter)
                    .show(ui);
                for row in &out.galley.rows {
                    let xs: Vec<f32> = row.glyphs.iter().filter(|g| g.chr == '|').map(|g| g.pos.x).collect();
                    if !xs.is_empty() { pipe_xs.push(xs); }
                }
            });
        });
        let first = pipe_xs.first().expect("rows");
        for xs in pipe_xs.iter().skip(1) {
            assert_eq!(xs.len(), first.len());
            for (a, b) in first.iter().zip(xs) {
                assert!((a - b).abs() < 1.0, "columns must align: {first:?} vs {xs:?}");
            }
        }
    }

    fn pipe_positions(text: &str, wrap: f32, active_line: usize) -> Vec<Vec<f32>> {
        let mut buf = text.to_string();
        let mut rows = Vec::new();
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                    ui.fonts(|fonts| fonts.layout_job(markdown_job(text, wrap, active_line)))
                };
                let out = egui::TextEdit::multiline(&mut buf)
                    .id(egui::Id::new(("pipes", active_line, wrap as i32)))
                    .frame(false)
                    .desired_width(wrap)
                    .desired_rows(6)
                    .layouter(&mut layouter)
                    .show(ui);
                for row in &out.galley.rows {
                    let xs: Vec<f32> = row.glyphs.iter().filter(|g| g.chr == '|').map(|g| g.pos.x).collect();
                    if !xs.is_empty() {
                        rows.push(xs);
                    }
                }
            });
        });
        rows
    }

    #[test]
    fn a_table_with_markup_and_long_cells_still_joins_its_columns() {
        // A table of the kind people paste in: bold cells, inline code, a colon
        // rule and cells wide enough to need the whole editor.
        let text = "| Flavor | Base Spec | Key Additions | Portability |\n\
| :--- | :--- | :--- | :--- |\n\
| **CommonMark** | Native Markdown | None (strict baseline) | Universal |\n\
| **GFM** | CommonMark | Tables, task lists, strikethrough, autolinks | Very high |\n\
| **Obsidian (OFM)** | CommonMark + GFM | Wikilinks, embeds, block IDs, callouts, `==highlights==` | Medium |\n\
| **AI Chat Apps** | GFM | LaTeX math (`$...$`), custom UI tags | High |\n";
        for active in [99usize, 3, 5] {
            let rows = pipe_positions(text, 1400.0, active);
            let first = rows.first().expect("rows");
            for xs in rows.iter().skip(1) {
                assert_eq!(xs.len(), first.len(), "caret {active}: {rows:?}");
                for (a, b) in first.iter().zip(xs) {
                    assert!(
                        (a - b).abs() < 1.0,
                        "caret {active}: columns must align: {first:?} vs {xs:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_wide_table_reserves_one_grid_block() {
        let text = "| Flavor | Base Spec | Key Additions | Portability |\n\
| :--- | :--- | :--- | :--- |\n\
| **CommonMark** | Native Markdown | None (strict baseline) | Universal |\n\
| **GFM** | CommonMark | Tables, task lists, strikethrough, autolinks | Very high |\n";
        let mut seen = 0usize;
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let blocks = ui_blocks::plan(ui, text, None, 99, 520.0, None);
                seen = blocks.len();
                assert_eq!(blocks.len(), 1, "the table is drawn as one block");
                let block = &blocks[0];
                assert_eq!((block.first, block.last), (0, 3));
                assert!(block.height > 60.0, "room for four rows: {}", block.height);
                assert!(
                    matches!(block.kind, ui_blocks::Kind::Table(_)),
                    "it is a table grid"
                );
            });
        });
        assert_eq!(seen, 1);
    }

    #[test]
    fn a_table_stays_a_grid_while_the_caret_is_in_it() {
        let text = "| a | b |\n| --- | --- |\n| 1 | 2 |\n";
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for caret in 1..=3 {
                    let blocks = ui_blocks::plan(ui, text, None, caret, 520.0, None);
                    assert_eq!(blocks.len(), 1, "caret on line {caret} keeps the grid");
                }
            });
        });
    }

    #[test]
    fn layout_text_always_matches_buffer_for_editing() {
        let sample = "| a | long value |\n| --- | --- |\n| x | b |\n```rust\nfn main() {}\n\nlet x = 1;\n```\n";
        assert_eq!(flattened(&markdown_job(sample, 900.0, 99)), sample);
        assert_eq!(flattened(&markdown_job(sample, 900.0, 1)), sample);
    }

    #[test]
    fn layout_matches_buffer_on_every_caret_line() {
        // Indented fence with a language tag, whitespace-only lines both inside
        // and outside the fence — every one of these used to drop characters
        // from the galley when the caret sat on that line.
        let sample = "  ```rust\nfn main() {}\n   \n  ```\n   \n# heading\nplain\n";
        for active in 1..=sample.split('\n').count() {
            assert_eq!(
                flattened(&markdown_job(sample, 900.0, active)),
                sample,
                "active_line {active} must lay out the buffer verbatim"
            );
        }
    }

    #[test]
    fn fences_hide_pipe_lines_from_the_table_scanner() {
        let sample = "| a | b |\n| --- | --- |\n```\n| not | a | table |\n```\n| c | d |\n| --- | --- |\n";
        let kinds = table_kinds(sample);
        assert_eq!(
            kinds,
            vec![
                TableKind::Header,
                TableKind::Sep,
                TableKind::None, // fence open
                TableKind::None, // pipes inside the fence
                TableKind::None, // fence close
                TableKind::Header,
                TableKind::Sep,
                TableKind::None, // trailing empty line
            ]
        );
        let widths = table_width_map(sample);
        assert!(widths[0].len() == 2, "real table keeps two columns");
        assert!(
            widths[3].is_empty(),
            "fenced pipe line must not contribute column widths"
        );
    }

    #[test]
    fn table_columns_align_with_formatted_and_narrow_cells() {
        let text = "| `code` | Value |\n| --- | --- |\n| a | **bold** |\n|z|y|\n";
        let mut buf = text.to_string();
        let mut pipe_xs: Vec<Vec<f32>> = Vec::new();
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut layouter = |ui: &egui::Ui, text: &str, wrap: f32| {
                    ui.fonts(|fonts| fonts.layout_job(markdown_job(text, wrap, 99)))
                };
                let out = egui::TextEdit::multiline(&mut buf)
                    .id(egui::Id::new("table-align-fmt"))
                    .frame(false)
                    .desired_width(800.0)
                    .desired_rows(5)
                    .layouter(&mut layouter)
                    .show(ui);
                for row in &out.galley.rows {
                    let xs: Vec<f32> = row.glyphs.iter().filter(|g| g.chr == '|').map(|g| g.pos.x).collect();
                    if !xs.is_empty() { pipe_xs.push(xs); }
                }
            });
        });
        let first = pipe_xs.first().expect("rows");
        for xs in pipe_xs.iter().skip(1) {
            assert_eq!(xs.len(), first.len());
            for (a, b) in first.iter().zip(xs) {
                assert!((a - b).abs() < 1.0, "columns must align: {first:?} vs {xs:?}");
            }
        }
    }

    #[test]
    fn row_line_map_counts_lines_not_wrapped_rows() {
        fn row(ends_with_newline: bool) -> egui::epaint::text::Row {
            egui::epaint::text::Row {
                section_index_at_start: 0,
                glyphs: Vec::new(),
                rect: egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(10.0, 14.0)),
                visuals: Default::default(),
                ends_with_newline,
            }
        }
        // line 1 wraps into two rows; line 2 is empty; line 3 wraps into two
        // rows; line 4 is the last, newline-less line.
        let rows = vec![row(false), row(true), row(true), row(false), row(true), row(false)];
        let got: Vec<(usize, bool)> = row_line_map(&rows)
            .iter()
            .map(|r| (r.line0, r.first))
            .collect();
        assert_eq!(
            got,
            vec![(0, true), (0, false), (1, true), (2, true), (2, false), (3, true)]
        );
    }

    #[test]
    fn fence_code_range_handles_closed_and_unclosed_fences() {
        let closed = ["```rust", "a", "b", "```", "after"];
        let fences = fence_lines(&closed);
        assert_eq!(fence_code_range(&closed, &fences, 0), 1..3);

        let empty = ["```", "```"];
        let fences = fence_lines(&empty);
        assert_eq!(fence_code_range(&empty, &fences, 0), 1..1);

        // An unclosed fence runs to the end — its last line is code too.
        let unclosed = ["```", "x", "y"];
        let fences = fence_lines(&unclosed);
        assert_eq!(fence_code_range(&unclosed, &fences, 0), 1..3);
    }

}

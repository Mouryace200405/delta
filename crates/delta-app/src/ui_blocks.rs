//! Pictures and diagrams drawn in place inside the editor.
//!
//! The buffer is never touched: a rendered block is laid out as transparent
//! 0.1px text whose last row is made tall (via `TextFormat::line_height`), and
//! the picture is painted over that row. Putting the caret inside the block
//! expands it back to its source, the way Obsidian does.
//!
//! TextEdit owns the text, so this is the only way to mix widgets into a note:
//! the characters stay exactly where they were, the cursor mapping keeps
//! working, and the block simply reads as a picture until you edit it.

use crate::ui_markdown::{self, BlockKind};
use crate::ui_editor;
use crate::{mermaid, theme, ui_image};
use egui::widgets::text_edit::TextEditOutput;
use egui::{Rect, Rounding, TextureHandle, Vec2};
use egui::Stroke;
use std::path::Path;

/// Room above and below a picture, so it does not touch the text around it.
pub const PADDING: f32 = 14.0;
const MAX_PICTURE_HEIGHT: f32 = 460.0;
const MIN_PICTURE_HEIGHT: f32 = 48.0;
/// Type size for a drawn formula, a little larger than note text.
const MATH_SIZE: f32 = 16.0;

pub enum Kind {
    Texture(TextureHandle),
    Mermaid(String),
    /// A formula: already converted from TeX, laid out and centred in its box.
    Math(String),
        Table(TableView),
}

/// How a column's cells sit against its edges.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

const CELL_PAD_X: f32 = 8.0;
const CELL_PAD_Y: f32 = 5.0;
const MIN_COLUMN: f32 = 46.0;
const MIN_ROW: f32 = 22.0;

/// A table measured once and then drawn as a grid: columns and rows join, and
/// a long cell wraps inside its own cell instead of breaking the table apart.
/// Clicking a cell puts the caret in its source text, so editing goes on in the
/// buffer and the grid comes back when the caret leaves the table.
pub struct TableView {
    rows: Vec<Vec<String>>,
    aligns: Vec<Align>,
    /// Buffer line of each row, so a click can find the cell in the text.
    lines: Vec<usize>,
    widths: Vec<f32>,
    heights: Vec<f32>,
    /// Each cell laid out with its inline marks, and the source char of every
    /// drawn char, so the caret can sit on the right letter.
    galleys: Vec<Vec<std::sync::Arc<egui::Galley>>>,
    maps: Vec<Vec<Vec<usize>>>,
}

fn row_line(line: &str) -> bool {
    let t = line.trim();
    t.starts_with('|') && t.ends_with('|') && t.matches('|').count() >= 2
}

fn rule_line(line: &str) -> bool {
    let t = line.trim();
    row_line(t) && t.chars().all(|ch| matches!(ch, '|' | '-' | ':' | ' ')) && t.contains('-')
}

/// Every table in the note as `(first, last)` buffer lines; fenced code is not
/// scanned. A run needs a rule line under its header, so plain pipe text stays
/// text.
fn table_runs(lines: &[&str]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut fence = false;
    let mut index = 0usize;
    while index < lines.len() {
        if lines[index].trim_start().starts_with("```") {
            fence = !fence;
            index += 1;
            continue;
        }
        let opens = !fence
            && row_line(lines[index])
            && index + 1 < lines.len()
            && rule_line(lines[index + 1]);
        if !opens {
            index += 1;
            continue;
        }
        let first = index;
        index += 2;
        while index < lines.len() && row_line(lines[index]) && !rule_line(lines[index]) {
            index += 1;
        }
        out.push((first, index - 1));
    }
    out
}

/// The trimmed text of each cell in a pipe row.
fn cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').map(|cell| cell.trim().to_string()).collect()
}

fn align_of(cell: &str) -> Align {
    let t = cell.trim();
    match (t.starts_with(':'), t.ends_with(':')) {
        (true, true) => Align::Center,
        (true, false) => Align::Left,
        (false, true) => Align::Right,
        (false, false) => Align::None,
    }
}

/// The drawn char that a source char lands on.
fn plain_index(map: &[usize], source: usize) -> usize {
    map.iter()
        .position(|at| *at >= source)
        .unwrap_or(map.len())
}

/// Row and column of the cell that holds `caret` (a char offset in the buffer).
fn editing_cell(lines: &[&str], first: usize, last: usize, caret: usize) -> Option<(usize, usize)> {
    let mut acc = 0usize;
    for (index, line) in lines.iter().enumerate() {
        let len = line.chars().count();
        if caret >= acc && caret <= acc + len {
            if index < first || index > last || rule_line(line) {
                return None;
            }
            let row = (first..=index).filter(|at| !rule_line(lines[*at])).count() - 1;
            let offset = caret - acc;
            let pipes = line.chars().take(offset).filter(|ch| *ch == '|').count();
            return Some((row, pipes.saturating_sub(1)));
        }
        acc += len + 1;
    }
    None
}

/// Measure a table so its columns fit `avail` points, and its rows are tall
/// enough for the wrapped cells. `None` for a run that is not a real table.
fn table_view(
    ui: &egui::Ui,
    lines: &[&str],
    first: usize,
    last: usize,
    avail: f32,
    editing: Option<(usize, usize)>,
) -> Option<TableView> {
    let body = egui::FontId::monospace(theme::mono_size());
    // No row is bold by itself: a cell is bold because it says `**bold**`, so
    // the header row reads like every other row and the marks always show.
    let bold_font = theme::bold(theme::mono_size());
    let italic_font = theme::italic(theme::mono_size());
    let code_font = egui::FontId::monospace(theme::mono_size() - 1.0);
    // Cells are laid out by the editor itself, so a cell holds every mark a
    // line holds: headings, lists, quotes, tasks, links, code and highlights.
    let faces = ui_editor::Faces {
        body: &body,
        bold: &bold_font,
        italic: &italic_font,
        code: &code_font,
    };

    let mut lines_of_rows: Vec<usize> = Vec::new();
    for line in first..=last {
        if !rule_line(lines[line]) {
            lines_of_rows.push(line);
        }
    }
    if lines_of_rows.len() < 2 {
        return None;
    }
    let mut rows: Vec<Vec<String>> = lines_of_rows.iter().map(|line| cells(lines[*line])).collect();
    let columns = rows.iter().map(|row| row.len()).max().unwrap_or(0);
    if columns == 0 {
        return None;
    }
    for row in rows.iter_mut() {
        row.resize(columns, String::new());
    }
    let rule = cells(lines[first + 1]);
    let aligns: Vec<Align> = (0..columns)
        .map(|index| rule.get(index).map(|cell| align_of(cell)).unwrap_or(Align::None))
        .collect();

    let mut natural = vec![0.0f32; columns];
    for (index, row) in rows.iter().enumerate() {
        for (column, cell) in row.iter().enumerate() {
            let (job, _) = ui_editor::cell_job(
                cell,
                &faces,
                theme::text(),
                editing == Some((index, column)),
                f32::INFINITY,
            );
            let width = ui.fonts(|fonts| fonts.layout_job(job).size().x);
            natural[column] = natural[column].max(width);
        }
    }
    for width in natural.iter_mut() {
        *width += CELL_PAD_X * 2.0;
    }
    let total: f32 = natural.iter().sum();
    let avail = avail.max(60.0);
    // Every column gets an equal floor, and the rest of the pane is shared by
    // how much wider than the floor each column wants to be. A long cell then
    // wraps inside its own column instead of widening the whole table.
    let floor = (avail / columns as f32).min(MIN_COLUMN);
    let extras: Vec<f32> = natural.iter().map(|width| (width - floor).max(0.0)).collect();
    let extra_total: f32 = extras.iter().sum();
    let room = (avail - floor * columns as f32).max(0.0);
    let widths: Vec<f32> = if total > avail && extra_total > 0.0 {
        extras
            .iter()
            .map(|extra| floor + extra * room / extra_total)
            .collect()
    } else {
        natural
    };

    let mut heights = Vec::with_capacity(rows.len());
    let mut galleys: Vec<Vec<std::sync::Arc<egui::Galley>>> = Vec::with_capacity(rows.len());
    let mut maps: Vec<Vec<Vec<usize>>> = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let mut height = MIN_ROW;
        let mut row_galleys = Vec::with_capacity(columns);
        let mut row_maps = Vec::with_capacity(columns);
        for (column, cell) in row.iter().enumerate() {
            let wrap = (widths[column] - CELL_PAD_X * 2.0).max(8.0);
            let (job, map) = ui_editor::cell_job(
                cell,
                &faces,
                theme::text(),
                editing == Some((index, column)),
                wrap,
            );
            let galley = ui.fonts(|fonts| fonts.layout_job(job));
            height = height.max(galley.size().y + CELL_PAD_Y * 2.0);
            row_galleys.push(galley);
            row_maps.push(map);
        }
        heights.push(height);
        galleys.push(row_galleys);
        maps.push(row_maps);
    }

    Some(TableView {
        rows,
        aligns,
        lines: lines_of_rows,
        widths,
        heights,
        galleys,
        maps,
    })
}

fn line_text(buf: &str, line: usize) -> &str {
    buf.split('\n').nth(line).unwrap_or("")
}

/// Char offset of the start of a buffer line.
fn line_start(buf: &str, line: usize) -> usize {
    let mut chars = 0usize;
    for (index, part) in buf.split('\n').enumerate() {
        if index == line {
            return chars;
        }
        chars += part.chars().count() + 1;
    }
    chars
}

/// Where a cell sits in the buffer, in chars: `(start, end)` of everything
/// between its pipes, and `(text_start, text_end)` of its text with the padding
/// spaces trimmed.
fn cell_bounds(buf: &str, line: usize, cell: usize) -> Option<(usize, usize, usize, usize)> {
    let chars: Vec<char> = line_text(buf, line).chars().collect();
    let base = line_start(buf, line);
    let mut pipes = 0usize;
    let mut start = None;
    let mut end = None;
    for (index, ch) in chars.iter().enumerate() {
        if *ch != '|' {
            continue;
        }
        pipes += 1;
        if start.is_none() && pipes == cell + 1 {
            start = Some(index + 1);
        } else if start.is_some() && pipes == cell + 2 {
            end = Some(index);
            break;
        }
    }
    let (raw_start, raw_end) = (start?, end?);
    let (mut left, mut right) = (raw_start, raw_end);
    while left < right && chars.get(left) == Some(&' ') {
        left += 1;
    }
    while right > left && chars.get(right - 1) == Some(&' ') {
        right -= 1;
    }
    Some((base + raw_start, base + raw_end, base + left, base + right))
}

/// Char offset of the first word in `cell` of the buffer line `line`.
fn cell_caret(buf: &str, line: usize, cell: usize) -> usize {
    cell_bounds(buf, line, cell)
        .map(|(_, _, text_start, _)| text_start)
        .unwrap_or_else(|| line_start(buf, line))
}

/// Where a drawn char sits inside its laid-out cell: `(x, y, row height)`.
fn caret_in_galley(galley: &egui::Galley, index: usize) -> (f32, f32, f32) {
    let mut seen = 0usize;
    for row in &galley.rows {
        for glyph in &row.glyphs {
            if seen == index {
                return (glyph.pos.x, row.rect.top(), row.rect.height());
            }
            seen += 1;
        }
        if seen == index {
            return (row.rect.right(), row.rect.top(), row.rect.height());
        }
    }
    match galley.rows.last() {
        Some(row) => (row.rect.right(), row.rect.top(), row.rect.height()),
        None => (0.0, 0.0, 0.0),
    }
}

/// The drawn char nearest a point inside a laid-out cell.
fn galley_index(galley: &egui::Galley, rel: Vec2) -> usize {
    let mut seen = 0usize;
    let last = galley.rows.len().saturating_sub(1);
    for (index, row) in galley.rows.iter().enumerate() {
        let inside = rel.y >= row.rect.top() && (rel.y < row.rect.bottom() || index == last);
        for glyph in &row.glyphs {
            if inside && rel.x < glyph.pos.x + glyph.advance_width * 0.5 {
                return seen;
            }
            seen += 1;
        }
    }
    seen
}

pub struct Rendered {
    /// First and last buffer line (0-based) the block occupies.
    pub first: usize,
    pub last: usize,
    /// Row height reserved for it, padding included.
    pub height: f32,
    pub kind: Kind,
}

/// Which blocks can be drawn, how tall they are, and the caret exemption for
/// the block being edited.
pub fn plan(
    ui: &egui::Ui,
    buf: &str,
    base: Option<&Path>,
    caret_line: usize,
    width: f32,
    #[allow(unused_variables)] caret: Option<usize>,
) -> Vec<Rendered> {
    let width = width.max(120.0);
    let mut out = Vec::new();
    for block in ui_markdown::blocks(buf) {
        // The caret is in this block (lines are 1-based in the editor).
        if caret_line >= block.first + 1 && caret_line <= block.last + 1 {
            continue;
        }

        let rendered = match &block.kind {
            BlockKind::Image(target) => {
                let Some(path) = ui_image::resolve(base, target) else {
                    continue;
                };
                let Some((texture, natural)) = ui_image::file_picture(ui.ctx(), &path) else {
                    continue;
                };
                Some((
                    fitted_height(natural, width),
                    Kind::Texture(texture),
                ))
            }
            BlockKind::Svg(code) => {
                let Some((texture, natural)) =
                    ui_image::svg_picture(ui.ctx(), code, width.min(900.0))
                else {
                    continue;
                };
                Some((
                    fitted_height(natural, width),
                    Kind::Texture(texture),
                ))
            }
            BlockKind::Mermaid(code) => {
                let Some(natural) = mermaid::size(ui, code) else {
                    continue;
                };
                Some((
                    fitted_height(natural, width),
                    Kind::Mermaid(code.clone()),
                ))
            }
            BlockKind::Math(code) => {
                let text = crate::math::to_unicode(code);
                let galley = ui.fonts(|fonts| {
                    fonts.layout(
                        text.clone(),
                        theme::italic(MATH_SIZE),
                        theme::math(),
                        (width - 24.0).max(40.0),
                    )
                });
                Some((
                    galley.size().y.max(MIN_PICTURE_HEIGHT),
                    Kind::Math(text),
                ))
            }
        };

        let Some((height, kind)) = rendered else {
            continue;
        };
        out.push(Rendered {
            first: block.first,
            last: block.last,
            height: height + PADDING,
            kind,
        });
    }

    // Tables read as a grid on desktop: joined borders and cells that wrap
    // inside themselves. The phone keeps the plain text it has always shown.
        {
        let lines: Vec<&str> = buf.split('\n').collect();
        for (first, last) in table_runs(&lines) {
            // Tables stay a grid even while they are edited: the caret is drawn
            // inside the cell, not in the raw pipes.
            // `width` is the editor's text area; the grid paints 22px inside
            // it, so plan the columns for exactly the box they are drawn in.
            // The cell with the caret shows its raw marks, as the caret line
            // does outside a table.
            let editing = caret.and_then(|at| editing_cell(&lines, first, last, at));
            let Some(view) = table_view(ui, &lines, first, last, width - 22.0, editing) else {
                continue;
            };
            let height: f32 = view.heights.iter().sum();
            out.push(Rendered {
                first,
                last,
                height: height + PADDING,
                kind: Kind::Table(view),
            });
        }
    }
    out
}

/// `(is_last_line, reserved_height)` for a buffer line inside a rendered block.
pub fn collapse(line: usize, blocks: &[Rendered]) -> Option<(bool, f32)> {
    blocks
        .iter()
        .find(|block| line >= block.first && line <= block.last)
        .map(|block| (line == block.last, block.height))
}

/// Paint each block's picture over the space its lines occupy. A click on a
/// drawn table returns the char offset of the cell it hit; the editor puts the
/// caret there, so the table opens for editing.
pub fn paint(
    ui: &egui::Ui,
    output: &TextEditOutput,
    blocks: &[Rendered],
    editor: egui::Id,
    #[allow(unused_variables)] buf: &str,
) -> (Option<usize>, Option<(usize, usize, usize)>) {
    #[allow(unused_mut)]
    let mut caret = None;
    #[allow(unused_mut)]
    let mut resize = None;
    // The caret char, from this frame's output or, when a redraw happens
    // between two loads, from the editor's stored cursor. A table cell must
    // show the caret the moment the editor has the keyboard.
    #[allow(unused_variables)]
    let caret_char = output
        .cursor_range
        .map(|range| range.primary.ccursor.index)
        .or_else(|| {
            if !ui.memory(|memory| memory.has_focus(editor)) {
                return None;
            }
            egui::widgets::text_edit::TextEditState::load(ui.ctx(), editor)
                .and_then(|state| state.cursor.char_range())
                .map(|range| range.primary.index)
        });
    if blocks.is_empty() {
        return (None, None);
    }
    let clip = ui.clip_rect().intersect(output.text_clip_rect);
    if clip.width() <= 0.0 {
        return (None, None);
    }
    let painter = ui.painter().with_clip_rect(clip);

    // Row rectangles in screen coordinates, tagged with their buffer line.
    let mut rows: Vec<(usize, Rect)> = Vec::with_capacity(output.galley.rows.len());
    let mut line0 = 0usize;
    for row in &output.galley.rows {
        rows.push((
            line0,
            Rect::from_min_max(
                output.galley_pos + row.rect.min.to_vec2(),
                output.galley_pos + row.rect.max.to_vec2(),
            ),
        ));
        if row.ends_with_newline {
            line0 += 1;
        }
    }

    for block in blocks {
        let mut area = Rect::NOTHING;
        for (line, rect) in &rows {
            if *line >= block.first && *line <= block.last {
                area = area.union(*rect);
            }
        }
        // The block's own box, before the pane clips it: a table draws its rows
        // from the true top, so a half-scrolled table never slides inside its
        // own space.
        let full = Rect::from_min_max(
            egui::pos2(output.text_clip_rect.left() + 6.0, area.top() + PADDING * 0.5),
            egui::pos2(
                output.text_clip_rect.right() - 16.0,
                area.bottom() - PADDING * 0.5,
            ),
        );
        let area = full.intersect(clip);
        if area.width() < 24.0 || area.height() < 12.0 {
            continue;
        }

        match &block.kind {
            Kind::Texture(texture) => {
                painter.rect_filled(area, Rounding::same(3.0), theme::bg_app());
                ui_image::paint_fit(&painter, area.shrink(2.0), texture);
            }
            Kind::Mermaid(code) => {
                painter.rect_filled(area, Rounding::same(3.0), theme::bg_app());
                let _ = mermaid::paint(&painter, area.shrink(4.0), code);
            }
            Kind::Math(text) => {
                painter.rect_filled(area, Rounding::same(3.0), theme::bg_card());
                let galley = painter.layout(
                    text.clone(),
                    theme::italic(MATH_SIZE),
                    theme::math(),
                    (area.width() - 24.0).max(40.0),
                );
                let at = egui::pos2(
                    area.center().x - galley.size().x * 0.5,
                    area.center().y - galley.size().y * 0.5,
                );
                painter.galley(at, galley, theme::math());
            }
                        Kind::Table(view) => {
                let grid = Rect::from_min_size(
                    full.min,
                    Vec2::new(
                        view.widths.iter().sum(),
                        view.heights.iter().sum(),
                    ),
                );
                // The table sits on the note's own surface, like a real note
                // table, and only the header row gets the card tint. An inline
                // code chip (a card shade) then still shows inside a cell.
                painter.rect_filled(grid, Rounding::same(3.0), theme::bg_app());
                if let Some(height) = view.heights.first() {
                    let header = Rect::from_min_size(
                        grid.min,
                        Vec2::new(grid.width(), *height),
                    );
                    painter.rect_filled(header, Rounding::same(3.0), theme::bg_card());
                }
                let mut y = grid.top();
                for (index, row) in view.rows.iter().enumerate() {
                    let height = view.heights[index];
                    let mut x = grid.left();
                    for (column, _cell) in row.iter().enumerate() {
                        let width = view.widths[column];
                        let rect =
                            Rect::from_min_size(egui::pos2(x, y), Vec2::new(width, height));
                        // Text stays inside its own cell, whatever the cell holds.
                        let inside = painter.with_clip_rect(rect.shrink(1.0));
                        let galley = view.galleys[index][column].clone();
                        let map = &view.maps[index][column];
                        let align = view.aligns.get(column).copied().unwrap_or(Align::None);
                        let text_x = match align {
                            Align::Center => x + ((width - galley.size().x) * 0.5).max(CELL_PAD_X),
                            Align::Right => {
                                (x + width - CELL_PAD_X - galley.size().x).max(x + CELL_PAD_X)
                            }
                            _ => x + CELL_PAD_X,
                        };
                        let text_y = (y + (height - galley.size().y) * 0.5).max(y + 1.0);
                        // Where the caret goes in this cell, if it is this one.
                        // Computed before the text is painted so the caret can
                        // land on top of it, never under a glyph.
                        let caret_at = match (caret_char, view.lines.get(index)) {
                            (Some(at), Some(line)) => {
                                cell_bounds(buf, *line, column).and_then(
                                    |(raw_start, raw_end, text_start, text_end)| {
                                        // The caret counts as inside the whole
                                        // cell, so a space typed at the end of
                                        // it still shows a caret.
                                        if at < raw_start || at > raw_end {
                                            return None;
                                        }
                                        let offset = at
                                            .saturating_sub(text_start)
                                            .min(text_end.saturating_sub(text_start));
                                        let plain_at = plain_index(map, offset);
                                        let (cx, cy, ch) = caret_in_galley(&galley, plain_at);
                                        Some((
                                            egui::pos2(text_x + cx, text_y + cy),
                                            ch.max(10.0),
                                        ))
                                    },
                                )
                            }
                            _ => None,
                        };
                        if column > 0 {
                            painter.vline(
                                x,
                                egui::Rangef::new(y, y + height),
                                Stroke::new(1.0, theme::line_soft()),
                            );
                        }
                        let hit = ui.interact(
                            rect,
                            ui.id().with(("table-cell", block.first, index, column)),
                            // A tap on a cell must not take the keyboard away.
                            egui::Sense {
                                click: true,
                                drag: false,
                                focusable: false,
                            },
                        );
                        if hit.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
                        }
                        if hit.clicked() {
                            if let Some(line) = view.lines.get(index) {
                                let at = hit
                                    .interact_pointer_pos()
                                    .unwrap_or_else(|| rect.center());
                                let rel = egui::vec2(at.x - text_x, at.y - text_y);
                                let plain_at = galley_index(&galley, rel);
                                let source = map.get(plain_at).copied().unwrap_or(map.len());
                                caret = Some(cell_caret(buf, *line, column) + source);
                            }
                        }
                        inside.galley(egui::pos2(text_x, text_y), galley, theme::text());
                        if let Some((at, height)) = caret_at {
                            inside.vline(
                                at.x,
                                egui::Rangef::new(at.y, at.y + height),
                                Stroke::new(1.5, theme::accent()),
                            );
                        }
                        x += width;
                    }
                    y += height;
                    if index + 1 < view.rows.len() {
                        painter.hline(
                            egui::Rangef::new(grid.left(), x),
                            y,
                            Stroke::new(if index == 0 { 1.2 } else { 1.0 }, theme::line_soft()),
                        );
                    }
                }
                painter.rect_stroke(
                    grid,
                    Rounding::same(3.0),
                    Stroke::new(1.0, theme::line_soft()),
                );

                // The "+" bars and the four-dot grip ride the grid's own last
                // row and column, so they move with the table as it grows.
                let id = ui.id().with(("table-grip", block.first));
                let key = id.with("drag");
                let row_bar = Rect::from_min_size(
                    egui::pos2(grid.left(), grid.bottom() + 1.0),
                    Vec2::new(grid.width().max(16.0), 7.0),
                );
                // The column "+" sits just outside the right edge, and inside
                // it when the window is too narrow to leave that room.
                let column_x = if full.right() - grid.right() >= 9.0 {
                    grid.right() + 1.0
                } else {
                    grid.right() - 8.0
                };
                let column_bar = Rect::from_min_size(
                    egui::pos2(column_x, grid.top()),
                    Vec2::new(7.0, grid.height().max(16.0)),
                );
                let add_row = ui.interact(row_bar, id.with("add-row"), egui::Sense::click());
                let add_column =
                    ui.interact(column_bar, id.with("add-column"), egui::Sense::click());
                for (hot, bar) in [(add_row.hovered(), row_bar), (add_column.hovered(), column_bar)]
                {
                    painter.rect_filled(
                        bar,
                        Rounding::same(1.0),
                        if hot { theme::accent() } else { theme::line_soft() },
                    );
                    if hot {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    painter.text(
                        bar.center(),
                        egui::Align2::CENTER_CENTER,
                        "+",
                        egui::FontId::monospace(9.0),
                        if hot { theme::text() } else { theme::text_dim() },
                    );
                }
                if add_row.clicked() {
                    resize = Some((block.first, view.rows.len() + 1, view.widths.len()));
                }
                if add_column.clicked() {
                    resize = Some((block.first, view.rows.len(), view.widths.len() + 1));
                }

                // Four dots in the corner: drag right for columns, down for rows.
                let size = 11.0;
                let grip = Rect::from_min_size(
                    egui::pos2(grid.right() - size - 2.0, grid.bottom() - size - 2.0),
                    Vec2::new(size, size),
                );
                let response = ui.interact(
                    grip.expand(2.0),
                    id.with("grip"),
                    egui::Sense::click_and_drag(),
                );
                let active = response.hovered() || response.dragged();
                if active {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                }
                if response.drag_started() {
                    ui.data_mut(|data| {
                        data.insert_temp(
                            key,
                            TableDrag {
                                rows: view.rows.len(),
                                columns: view.widths.len(),
                                dx: 0.0,
                                dy: 0.0,
                            },
                        )
                    });
                }
                if response.dragged() {
                    let delta = response.drag_delta();
                    if let Some(mut drag) = ui.data(|data| data.get_temp::<TableDrag>(key)) {
                        drag.dx += delta.x;
                        drag.dy += delta.y;
                        ui.data_mut(|data| data.insert_temp(key, drag));
                        ui.ctx().request_repaint();
                    }
                }
                let step_x = (grid.width() / view.widths.len().max(1) as f32).max(12.0);
                let step_y = (grid.height() / view.rows.len().max(1) as f32).max(10.0);
                let preview = ui.data(|data| data.get_temp::<TableDrag>(key)).map(|drag| {
                    let rows = (drag.rows as f32 + (drag.dy / step_y).round()) as i64;
                    let columns = (drag.columns as f32 + (drag.dx / step_x).round()) as i64;
                    (rows.clamp(1, 60) as usize, columns.clamp(1, 16) as usize)
                });
                if response.drag_stopped() {
                    if let Some((rows, columns)) = preview {
                        if rows != view.rows.len() || columns != view.widths.len() {
                            resize = Some((block.first, rows, columns));
                        }
                    }
                    ui.data_mut(|data| data.remove_temp::<TableDrag>(key));
                }
                painter.rect_filled(
                    grip,
                    Rounding::same(2.0),
                    if active { theme::bg_active() } else { theme::bg_card() },
                );
                painter.rect_stroke(
                    grip,
                    Rounding::same(2.0),
                    Stroke::new(1.0, if active { theme::accent() } else { theme::line_soft() }),
                );
                let dot = if active { theme::accent() } else { theme::text_dim() };
                for dx in [-2.6f32, 2.6] {
                    for dy in [-2.6f32, 2.6] {
                        painter.circle_filled(grip.center() + egui::vec2(dx, dy), 1.15, dot);
                    }
                }
                if let Some((rows, columns)) = preview {
                    let galley = painter.layout_no_wrap(
                        format!("{rows} x {columns}"),
                        egui::FontId::monospace(10.0),
                        theme::text(),
                    );
                    let at = egui::pos2(
                        (grip.left() - galley.size().x - 8.0).max(full.left() + 1.0),
                        grip.center().y - galley.size().y * 0.5,
                    );
                    let box_rect = Rect::from_min_size(at, galley.size()).expand(4.0);
                    painter.rect_filled(box_rect, Rounding::same(2.0), theme::bg_card());
                    painter.rect_stroke(
                        box_rect,
                        Rounding::same(2.0),
                        Stroke::new(1.0, theme::line_soft()),
                    );
                    painter.galley(at, galley, theme::text());
                }
            }
        }
    }
    (caret, resize)
}

/// A table grip mid-drag: the shape it started at and how far it has moved.
#[derive(Clone, Copy, Default)]
struct TableDrag {
    rows: usize,
    columns: usize,
    dx: f32,
    dy: f32,
}

/// Height a picture needs once it is fitted to `width`.
fn fitted_height(natural: Vec2, width: f32) -> f32 {
    if natural.x <= 0.0 || natural.y <= 0.0 {
        return MIN_PICTURE_HEIGHT;
    }
    let height = if natural.x > width {
        natural.y * width / natural.x
    } else {
        natural.y
    };
    height.clamp(MIN_PICTURE_HEIGHT, MAX_PICTURE_HEIGHT)
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;

    #[test]
    fn a_pipe_run_with_a_rule_is_a_table_and_fenced_pipes_are_not() {
        let text = "| a | b |\n| --- | --- |\n| 1 | 2 |\n\n```\n| not | a |\n| --- | - |\n```\n\n| c | d |\n| --- | --- |\n";
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(table_runs(&lines), vec![(0, 2), (9, 10)]);
    }

    #[test]
    fn a_dollar_run_is_one_math_block() {
        let text = "a\n$$\n\\frac{1}{2}\n$$\nb\n";
        let blocks = ui_markdown::blocks(text);
        assert_eq!(blocks.len(), 1, "one formula");
        assert_eq!((blocks[0].first, blocks[0].last), (1, 3));
        assert!(
            matches!(blocks[0].kind, BlockKind::Math(ref code) if code.contains("frac")),
            "the TeX source is kept"
        );
        // A formula written on one line is a block of one line.
        let one = ui_markdown::blocks("$$ E = mc^2 $$\n");
        assert_eq!((one[0].first, one[0].last), (0, 0));
    }

    #[test]
    fn a_pipe_line_without_a_rule_stays_plain_text() {
        let lines: Vec<&str> = "| just | words |\nmore words".split('\n').collect();
        assert!(table_runs(&lines).is_empty());
    }

    /// The four faces a cell is laid out with.
    fn cell_faces() -> (
        egui::FontId,
        egui::FontId,
        egui::FontId,
        egui::FontId,
    ) {
        (
            egui::FontId::monospace(theme::mono_size()),
            theme::bold(theme::mono_size()),
            theme::italic(theme::mono_size()),
            egui::FontId::monospace(theme::mono_size() - 1.0),
        )
    }

    #[test]
    fn cells_split_on_pipes_and_marks_keep_their_words() {
        assert_eq!(cells("| a | **b** |"), vec!["a", "**b**"]);

        let (body, bold, italic, code) = cell_faces();
        let faces = ui_editor::Faces {
            body: &body,
            bold: &bold,
            italic: &italic,
            code: &code,
        };
        for text in [
            "**bold** and `code`",
            "[words](https://x) here",
            "==marked==",
            "~~gone~~ and *ital*",
            "a | b",
        ] {
            let (job, map) = ui_editor::cell_job(text, &faces, theme::text(), false, 400.0);
            assert_eq!(job.text, text, "every char of {text:?} is laid out");
            assert_eq!(map, (0..text.chars().count()).collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_cell_draws_bold_italic_strike_highlight_and_code() {
        let (body, bold, italic, code) = cell_faces();
        let faces = ui_editor::Faces {
            body: &body,
            bold: &bold,
            italic: &italic,
            code: &code,
        };
        let (job, _) = ui_editor::cell_job(
            "**b** *i* ~~s~~ ==m== `c`",
            &faces,
            theme::text(),
            false,
            400.0,
        );
        let section = |text: &str| {
            job.sections
                .iter()
                .find(|section| &job.text[section.byte_range.clone()] == text)
                .map(|section| section.format.clone())
                .unwrap_or_else(|| panic!("no run {text:?} in {:?}", job.text))
        };
        assert_eq!(section("b").font_id, bold);
        assert_eq!(section("i").font_id, italic);
        assert!(section("s").strikethrough != Stroke::NONE, "strike is drawn");
        assert_ne!(section("m").background, egui::Color32::TRANSPARENT, "marked");
        assert_eq!(section("c").font_id, code);
        // A mark that is not being edited takes no room at all.
        assert!(section("**").font_id.size < 1.0, "the mark is hidden");
    }

    #[test]
    fn a_cell_holds_the_same_marks_as_a_line() {
        let (body, bold, italic, code) = cell_faces();
        let faces = ui_editor::Faces {
            body: &body,
            bold: &bold,
            italic: &italic,
            code: &code,
        };
        for cell in [
            "# Heading",
            "### Deep",
            "- item",
            "1. step",
            "> quote",
            "- [x] done",
            "[[wiki]]",
            "[link](https://x)",
            "![alt](a.png)",
            "==marked==",
            "~~gone~~",
            "`code`",
            "**bold**",
            "*italic*",
        ] {
            let (job, map) = ui_editor::cell_job(cell, &faces, theme::text(), false, 400.0);
            assert_eq!(job.text, cell, "every char of {cell:?} is laid out");
            assert_eq!(map.len(), cell.chars().count(), "{cell:?}");
            assert!(
                job.sections.iter().any(|section| {
                    section.format.color != egui::Color32::TRANSPARENT
                        && section.format.font_id.size >= theme::mono_size() - 1.0
                }),
                "{cell:?} draws visible words"
            );
        }
    }

    #[test]
    fn the_cell_under_the_caret_shows_its_marks_and_keeps_its_style() {
        let (body, bold_font, italic_font, code) = cell_faces();
        let faces = ui_editor::Faces {
            body: &body,
            bold: &bold_font,
            italic: &italic_font,
            code: &code,
        };
        let (job, map) = ui_editor::cell_job("**b** *i*", &faces, theme::text(), true, 400.0);
        assert_eq!(job.text, "**b** *i*", "the raw marks are drawn");
        assert_eq!(map, vec![0, 1, 2, 3, 4, 5, 6, 7, 8]);
        let format = |text: &str| {
            job.sections
                .iter()
                .find(|section| &job.text[section.byte_range.clone()] == text)
                .map(|section| section.format.clone())
                .unwrap_or_else(|| panic!("no run {text:?} in {:?}", job.text))
        };
        assert_eq!(format("**").color, theme::gutter(), "marks are dimmed");
        assert_eq!(format("b").font_id, bold_font, "bold stays bold");
        assert_eq!(format("i").font_id, italic_font, "italic stays italic");
    }

    #[test]
    fn the_caret_finds_its_row_and_column() {
        let text = "| a | b |\n| --- | --- |\n| 1 | two |\n";
        let lines: Vec<&str> = text.split('\n').collect();
        let at = |line: usize, offset: usize| -> usize {
            let mut chars = 0usize;
            for part in text.split('\n').take(line) {
                chars += part.chars().count() + 1;
            }
            chars + offset
        };
        // 't' of "two" is in the second body cell.
        assert_eq!(editing_cell(&lines, 0, 2, at(2, 6)), Some((1, 1)));
        // 'a' of the header is in the first header cell.
        assert_eq!(editing_cell(&lines, 0, 2, at(0, 2)), Some((0, 0)));
        // The rule line holds no cell.
        assert_eq!(editing_cell(&lines, 0, 2, at(1, 2)), None);
        // A caret after the table belongs to no cell.
        assert_eq!(editing_cell(&lines, 0, 2, at(3, 0)), None);
    }

    #[test]
    fn align_colons_read_as_column_edges() {
        assert_eq!(align_of(":---"), Align::Left);
        assert_eq!(align_of(":---:"), Align::Center);
        assert_eq!(align_of("---:"), Align::Right);
        assert_eq!(align_of("---"), Align::None);
    }

    fn headless(mut frame: impl FnMut(&egui::Context)) {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        for _ in 0..2 {
            let _ = ctx.run(egui::RawInput::default(), &mut frame);
        }
    }

    #[test]
    fn a_long_cell_wraps_inside_its_column_instead_of_widening_the_table() {
        let long = "a sentence that keeps going ".repeat(12);
        let text = format!("| a | b |\n| --- | --- |\n| {long} | 2 |\n");
        let lines: Vec<&str> = text.split('\n').collect();
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let view = table_view(ui, &lines, 0, 2, 400.0, None).expect("a table");
                let width: f32 = view.widths.iter().sum();
                assert!(width <= 400.5, "the grid fits the pane: {width}");
                assert!(width > 300.0, "it still uses the room: {width}");
                assert!(
                    view.heights[1] > 60.0,
                    "the long cell wraps into several lines: {}",
                    view.heights[1]
                );
                assert!(view.heights[0] < view.heights[1], "the header stays one line");
            });
        });
    }

    #[test]
    fn a_narrow_pane_still_keeps_every_column_inside() {
        let text = "| Flavor | Base Spec | Key Additions | Portability |\n\
| --- | --- | --- | --- |\n\
| **GFM** | CommonMark | Tables, task lists, strikethrough | Very high |\n";
        let lines: Vec<&str> = text.split('\n').collect();
        headless(|ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for avail in [600.0f32, 360.0, 240.0] {
                    let view = table_view(ui, &lines, 0, 2, avail, None).expect("a table");
                    let width: f32 = view.widths.iter().sum();
                    assert!(width <= avail + 0.5, "avail {avail}: grid is {width} wide");
                }
            });
        });
    }

    #[test]
    fn a_click_lands_on_the_first_word_of_its_cell() {
        let buf = "| a | bee |\n| --- | --- |\n| 1 | two |\n";
        let at = cell_caret(buf, 2, 1);
        let rest: String = buf.chars().skip(at).collect();
        assert!(rest.starts_with("two"), "caret at {at}: {rest:?}");
        let at = cell_caret(buf, 0, 0);
        let rest: String = buf.chars().skip(at).collect();
        assert!(rest.starts_with("a |"), "{rest:?}");
        let (_, _, start, end) = cell_bounds(buf, 2, 1).expect("a cell");
        assert_eq!((start, end), (cell_caret(buf, 2, 1), cell_caret(buf, 2, 1) + 3));
    }

    #[test]
    fn a_space_typed_at_the_end_of_a_cell_is_inside_the_cell() {
        let buf = "| a | b |\n| --- | --- |\n| 1 | two  |\n";
        let (raw_start, raw_end, text_start, text_end) = cell_bounds(buf, 2, 1).expect("a cell");
        let typed_space = text_end + 1;
        assert!(
            typed_space >= raw_start && typed_space <= raw_end,
            "the caret after a typed space is still in the cell: {raw_start}..{raw_end}"
        );
        assert!(text_start < text_end);
    }

    #[test]
    fn the_caret_map_follows_the_drawn_letters() {
        let (body, bold, italic, code) = cell_faces();
        let faces = ui_editor::Faces {
            body: &body,
            bold: &bold,
            italic: &italic,
            code: &code,
        };
        // A link keeps all of its source chars too, so the url no longer
        // shifts the caret in the cell.
        let text = "a [link](https://x) b";
        let (job, map) = ui_editor::cell_job(text, &faces, theme::text(), false, 400.0);
        assert_eq!(job.text, text);
        for at in 0..text.chars().count() {
            assert_eq!(plain_index(&map, at), at, "source char {at}");
        }
        assert_eq!(plain_index(&map, text.chars().count()), map.len());
    }
}

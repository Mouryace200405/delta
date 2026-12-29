//! A note document: one live editor, with pictures and diagrams drawn in place.
//!
//! Markdown is editable in place with line numbers; the editor styles headings,
//! tasks and code while you type (see `ui_editor`). An image line or an `svg` /
//! `mermaid` fence reads as the picture it describes until the caret moves into
//! it, when it opens back up as source (see `ui_blocks`). Dropping an image file
//! copies it into the vault's `assets/` and embeds it.

use crate::{theme, ui_editor, ui_image, ui_kit};
use delta_core::notes;
use delta_core::Vault;
use egui::{Align, Align2, FontId, Layout, Stroke};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Find-in-note state, alive while the search bar is open.
pub struct FindBar {
    pub query: String,
    pub current: usize,
    pub focus: bool,
}

impl Default for FindBar {
    fn default() -> Self {
        Self {
            query: String::new(),
            current: 0,
            focus: false,
        }
    }
}

pub struct NoteDoc {
    pub path: PathBuf,
    /// Find-in-note bar, open while searching this note.
    pub find: Option<FindBar>,
    pub buf: String,
    pub saved: String,
    pub error: Option<String>,
    pub dirty_since: Option<Instant>,
    pub line: usize,
    pub column: usize,
    /// Caret of the second pane, so a split view has two independent cursors.
    pub line2: usize,
    pub column2: usize,
    /// Files dropped on the window this frame, waiting to be embedded.
    dropped: Vec<PathBuf>,
    /// A toolbar button was pressed: give the caret back on the next frame.
    refocus: bool,
    /// A `[[note]]` the reader clicked, waiting to be opened by name.
    pub open_link: Option<String>,
}

impl NoteDoc {
    pub fn load(vault: &Vault, path: PathBuf) -> Result<Self, String> {
        let text = notes::read_note(vault, &path).map_err(|err| err.to_string())?;
        Ok(Self {
            path,
            buf: text.clone(),
            saved: text,
            error: None,
            dirty_since: None,
            line: 1,
            column: 1,
            line2: 1,
            column2: 1,
            dropped: Vec::new(),
            refocus: false,
            find: None,
            open_link: None,
        })
    }

    pub fn is_dirty(&self) -> bool {
        self.buf != self.saved
    }

    pub fn mark_dirty(&mut self) {
        if self.dirty_since.is_none() {
            self.dirty_since = Some(Instant::now());
        }
    }

    pub fn save(&mut self, vault: &Vault, path: &Path) -> Result<(), String> {
        if !self.is_dirty() {
            return Ok(());
        }
        notes::write_note(vault, path, &self.buf).map_err(|err| err.to_string())?;
        self.saved = self.buf.clone();
        self.dirty_since = None;
        Ok(())
    }

    /// The file name alone; a title is never empty.
    pub fn title(&self) -> String {
        let title = self
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default();
        if title.trim().is_empty() {
            "Untitled".to_string()
        } else {
            title
        }
    }

    pub fn line_count(&self) -> usize {
        self.buf.lines().count().max(1)
    }

    pub fn word_count(&self) -> usize {
        self.buf.split_whitespace().count()
    }
}

/// What a toolbar cell asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Markup(Markup),
    /// Read the note, or the selection, out loud. Desktop only: the phone has
    /// no local voice.
    #[cfg(not(target_os = "android"))]
    Speak,
}

/// One row of markdown tools that scrolls sideways, in a strip of an exact
/// height. A scroll area left in the page would grow to fit its content and
/// push the editor off the bottom of the screen.
fn tool_strip(
    ui: &mut egui::Ui,
    side: usize,
    height: f32,
    compact: bool,
    doc: &mut NoteDoc,
) -> Option<Tool> {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(width);
            ui.set_height(height);
            egui::ScrollArea::horizontal()
                .id_salt(("note-tools", side))
                .max_height(height)
                .auto_shrink([false, false])
                .drag_to_scroll(true)
                .show(ui, |ui| ui.horizontal(|ui| tool_row(ui, doc, compact)))
                .inner
                .inner
        },
    )
    .inner
}

/// The markdown tools, one row: the syntax buttons and, on the right, reading
/// aloud beside find. Returns the tool that was pressed.
fn tool_row(ui: &mut egui::Ui, doc: &mut NoteDoc, compact: bool) -> Option<Tool> {
    let mut tool = None;
    ui.spacing_mut().item_spacing.x = if compact { 4.0 } else { 2.0 };
    // The phone keeps paste in its own popup, not in this formatting row.
    for kind in Markup::ALL {
        if tool_button(ui, kind, compact).clicked() {
            tool = Some(Tool::Markup(kind));
        }
    }

    // On a phone the find toggle sits at the end of the same scrolling row:
    // a trailing right-to-left layout has no edge to align to in there.
    if compact {
        if find_button(ui, doc, true).clicked() {
            toggle_find(doc);
        }
    } else {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if find_button(ui, doc, false).clicked() {
                toggle_find(doc);
            }
            // Reading sits beside find: the two quiet tools of a note.
            #[cfg(not(target_os = "android"))]
            if speak_button(ui).clicked() {
                tool = Some(Tool::Speak);
            }
        });
    }
    tool
}

/// The read-aloud toggle. Accent while it speaks, so a second press stops it.
#[cfg(not(target_os = "android"))]
fn speak_button(ui: &mut egui::Ui) -> egui::Response {
    let reading = crate::tts::speaking();
    let tint = if reading {
        theme::accent()
    } else {
        theme::text_faint()
    };
    let status = crate::tts::status();
    let hint = if reading && !status.is_empty() {
        format!("stop reading aloud — {status}")
    } else if reading {
        "stop reading aloud".to_string()
    } else {
        "read this note aloud (Eleanor)".to_string()
    };
    ui_kit::icon_button_tinted(ui, ui_kit::Icon::Speaker, &hint, tint, theme::text())
}

/// The find-in-note toggle, drawn at touch size on a phone.
fn find_button(ui: &mut egui::Ui, doc: &NoteDoc, compact: bool) -> egui::Response {
    let tint = if doc.find.is_some() {
        theme::accent()
    } else {
        theme::text_faint()
    };
    if !compact {
        return ui_kit::icon_button_tinted(
            ui,
            ui_kit::Icon::Search,
            "find in this note",
            tint,
            theme::text(),
        );
    }

    let (rect, response) = ui.allocate_exact_size(egui::vec2(40.0, 38.0), egui::Sense::click());
    if response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, theme::radius_sm(), theme::bg_active());
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_sm(), theme::bg_hover());
    }
    let glyph = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(18.0));
    ui_kit::draw_icon(ui.painter(), glyph, ui_kit::Icon::Search, tint);
    response.on_hover_text("find in this note")
}

fn toggle_find(doc: &mut NoteDoc) {
    doc.find = if doc.find.is_some() {
        None
    } else {
        Some(FindBar {
            focus: true,
            ..Default::default()
        })
    };
}

/// `side` is 0 for the normal pane and 1 for the second pane of a split, so the
/// two views of one document keep their own caret and widget ids.
pub fn body(ui: &mut egui::Ui, vault: &Vault, doc: &mut NoteDoc, side: usize, compact: bool) {
    let id = ui.id().with(("note-editor", doc.path.clone(), side));

    // A toolbar press takes keyboard focus from the note; take it back so the
    // caret stays where the tool wrote (and the caret line keeps its markers).
    if std::mem::take(&mut doc.refocus) {
        ui.ctx().memory_mut(|memory| memory.request_focus(id));
        ui.ctx().request_repaint();
    }

    let mut line = if side == 1 { doc.line2 } else { doc.line };
    let mut column = if side == 1 { doc.column2 } else { doc.column };

    doc.dropped = ui.ctx().input(|input| {
        input
            .raw
            .dropped_files
            .iter()
            .filter_map(|file| file.path.clone())
            .collect()
    });
    let dropped = embed_dropped(vault, doc, &mut line, &mut column);
    let pasted = paste_at(
        ui.ctx(),
        id,
        vault.root(),
        &mut doc.buf,
        &mut line,
        &mut column,
        &mut doc.error,
    );
    if pasted {
        doc.mark_dirty();
    }
    if dropped || pasted {
        place_caret(ui.ctx(), id, &doc.buf, line, column);
    }

    // A table is edited as a grid: Tab walks its cells, Shift+Tab walks back,
    // and Enter starts the next row. Only the note's own editor does this.
    if !compact && ui.ctx().memory(|memory| memory.has_focus(id)) {
        let (from, to) = selected_chars(ui.ctx(), id, &doc.buf, line, column);
        if from == to {
            // A table is lined up when the caret leaves it, the way Obsidian
            // does it. Rewriting it on every key would eat the space just typed
            // at the end of a cell.
            let at_caret = byte_of(&doc.buf, from);
            let open_key = id.with(("table-open", side));
            match tables::table_line(&doc.buf, at_caret) {
                Some(first) => ui.data_mut(|data| data.insert_temp(open_key, first)),
                None => {
                    if let Some(first) = ui.data(|data| data.get_temp::<usize>(open_key)) {
                        ui.data_mut(|data| data.remove_temp::<usize>(open_key));
                        let start = byte_of(&doc.buf, char_at(&doc.buf, first + 1, 1));
                        if tables::tidy(&mut doc.buf, start).is_some() {
                            doc.mark_dirty();
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
            if let Some(op) = tables::take_key(ui.ctx(), &doc.buf, from) {
                tables::apply(ui.ctx(), id, doc, op, line, column);
            }
        }
    }

    let words = doc.word_count();
    let lines = doc.line_count();

    // The title is the file name, once, without the path or its `.md`. On a
    // narrow screen it keeps its own line: the counters underneath, never
    // squeezed into the same row as the title.
    if compact {
        // The top bar already names the note, so the phone does not repeat it:
        // the counters get one quiet line and the editor keeps the rest.
        ui.horizontal(|ui| {
            ui_kit::meta(
                ui,
                format!("ln {line}, col {column} · {lines} lines · {words} words"),
            );
            if doc.is_dirty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui_kit::meta(ui, "unsaved");
                });
            }
        });
    } else if ui.available_width() < 460.0 {
        ui.add(
            egui::Label::new(
                egui::RichText::new(doc.title())
                    .size(14.0)
                    .family(theme::display_family())
                    .color(theme::text()),
            )
            .truncate(),
        );
        ui.horizontal(|ui| {
            ui_kit::meta(
                ui,
                format!("ln {line}, col {column} · {lines} lines · {words} words"),
            );
            if doc.is_dirty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui_kit::meta(ui, "unsaved");
                });
            }
        });
    } else {
        ui.horizontal(|ui| {
            ui_kit::title(ui, doc.title(), 14.0);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui_kit::meta(
                    ui,
                    format!("ln {}, col {} · {} lines · {} words", line, column, lines, words),
                );
                if doc.is_dirty() {
                    ui_kit::meta(ui, "unsaved");
                }
            });
        });
    }

    // Markdown tools: each writes its syntax into the file at the caret, or
    // around the selection. On a phone the row scrolls sideways rather than
    // squeezing the buttons past the edge.
    let tool = if compact {
        tool_strip(ui, side, 40.0, true, doc)
    } else if ui.available_width() < 520.0 {
        tool_strip(ui, side, 24.0, false, doc)
    } else {
        ui.horizontal(|ui| tool_row(ui, doc, false)).inner
    };

    if let Some(tool) = tool {
        match tool {
            Tool::Markup(kind) => {
                let before = doc.buf.clone();
                let (from, to) = selected_chars(ui.ctx(), id, &doc.buf, line, column);
                let (from, to) = apply_markup(&mut doc.buf, from, to, kind);
                place_selection(ui.ctx(), id, from, to);
                if doc.buf != before {
                    doc.mark_dirty();
                }
                doc.refocus = true;
                ui.ctx().request_repaint();
            }
            #[cfg(not(target_os = "android"))]
            Tool::Speak => {
                if crate::tts::speaking() {
                    crate::tts::stop();
                } else {
                    // A selection is what the reader asked for; otherwise the
                    // whole note, with its markdown read as words.
                    let (from, to) = selected_chars(ui.ctx(), id, &doc.buf, line, column);
                    let text = if to > from {
                        let (start, end) = (byte_of(&doc.buf, from), byte_of(&doc.buf, to));
                        doc.buf[start..end].to_string()
                    } else {
                        doc.buf.clone()
                    };
                    crate::tts::speak(&text);
                }
                doc.refocus = true;
                ui.ctx().request_repaint();
            }
        }
    }

    // Inside a table, a second strip edits its shape: rows, columns and the
    // whole block. Obsidian's table controls, where the caret already is.
    if !compact {
        if let Some((rows, columns)) = tables::shape(&doc.buf, line.saturating_sub(1)) {
            if let Some(op) = tables::bar(ui, rows, columns) {
                tables::apply(ui.ctx(), id, doc, op, line, column);
            }
        }
    }

    if let Some(err) = &doc.error {
        // One readable line, the full details on hover.
        let first = err.lines().next().unwrap_or(err).to_string();
        ui.add(
            egui::Label::new(egui::RichText::new(first).size(10.0).color(theme::danger()))
                .sense(egui::Sense::hover()),
        )
        .on_hover_text(err.clone());
    }

    // Find in this note: every match is marked, the current one stronger.
    let mut find_query = String::new();
    let mut find_current = None;
    if let Some(mut bar) = doc.find.take() {
        let mut close = false;
        let counted = ui_editor::find_matches(&doc.buf, &bar.query);
        ui.horizontal(|ui| {
            let entry = ui.add(
                egui::TextEdit::singleline(&mut bar.query)
                    .id(ui.id().with(("note-find", doc.path.clone(), side)))
                    .hint_text("find in this note")
                    .desired_width(200.0),
            );
            if bar.focus {
                entry.request_focus();
                bar.focus = false;
            }
            if !counted.is_empty() {
                bar.current = bar.current.min(counted.len() - 1);
            }
            ui_kit::meta(
                ui,
                format!(
                    "{} / {}",
                    if counted.is_empty() { 0 } else { bar.current + 1 },
                    counted.len()
                ),
            );
            if ui_kit::icon_button(ui, ui_kit::Icon::ChevronUp, "previous match").clicked()
                && !counted.is_empty()
            {
                bar.current = if bar.current == 0 {
                    counted.len() - 1
                } else {
                    bar.current - 1
                };
            }
            if ui_kit::icon_button(ui, ui_kit::Icon::ChevronDown, "next match").clicked()
                && !counted.is_empty()
            {
                bar.current = (bar.current + 1) % counted.len();
            }
            if ui_kit::icon_button(ui, ui_kit::Icon::Close, "close find").clicked()
                || ui.input(|input| input.key_pressed(egui::Key::Escape))
            {
                close = true;
            }
        });

        let matches = ui_editor::find_matches(&doc.buf, &bar.query);
        if !matches.is_empty() {
            bar.current = bar.current.min(matches.len() - 1);
        } else {
            bar.current = 0;
        }
        find_query = bar.query.clone();
        find_current = matches.get(bar.current).map(|range| range.start);

        if close {
            doc.find = None;
        } else {
            doc.find = Some(bar);
        }
        ui.add_space(2.0);
    }

    ui.add_space(3.0);
    ui_kit::hairline(ui);
    ui.add_space(2.0);

    let result = ui_editor::markdown_editor_scrolling(
        ui,
        id,
        &mut doc.buf,
        line,
        vault.root(),
        ui_editor::Find {
            query: &find_query,
            current: find_current,
        },
    );
    line = result.line;
    column = result.column;
    if side == 1 {
        doc.line2 = line;
        doc.column2 = column;
    } else {
        doc.line = line;
        doc.column = column;
    }
    if result.changed {
        doc.mark_dirty();
    }
    // A clicked `[[note]]` is opened by the document area, which knows the tabs.
    if let Some(target) = result.open_wiki {
        doc.open_link = Some(target);
    }
    // A table grip dragged in the editor: write the shape it reached.
    if let Some((first, rows, columns)) = result.table_resize {
        tables::apply_resize(ui.ctx(), id, doc, first, rows, columns);
    }
    // The phone has no Ctrl+C, and Android draws no text menu for a note that
    // egui paints, so a selection brings up the app's own copy menu.
    if compact {
        selection_menu(ui.ctx(), vault, id, doc);
    }
}

/// What a key of the phone copy menu asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Copy,
    Cut,
    Paste,
    All,
}

/// The phone's copy menu. Android draws one for its own text widgets; the note
/// is drawn by egui, so it carries its own. It appears only while text is
/// selected \u2014 just above the caret \u2014 and takes no room from the page otherwise.
fn selection_menu(ctx: &egui::Context, vault: &Vault, id: egui::Id, doc: &mut NoteDoc) {
    if !crate::ui_mobile::active() {
        return;
    }
    let mut line = doc.line;
    let mut column = doc.column;
    let (from, to) = selected_chars(ctx, id, &doc.buf, line, column);
    // A held finger opens the popup even on blank paper, where it has no word
    // to select; the keys that need a selection then read dim.
    let open = ctx
        .data(|data| data.get_temp::<bool>(id.with("phone-menu")))
        .unwrap_or(false);
    // A scroll or a used key puts the popup away; the selection itself stays.
    let hidden = ctx
        .data(|data| data.get_temp::<bool>(id.with("phone-menu-off")))
        .unwrap_or(false);
    if !open && (to <= from || hidden) {
        return;
    }
    let selected = to > from;

    let screen = ctx.screen_rect();
    let caret = ctx
        .data(|data| data.get_temp::<egui::Rect>(id.with("caret-rect")))
        .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0);
    // The whole selection, so a multi-line choice puts the popup above its
    // first line instead of over the text.
    let selection = ctx
        .data(|data| data.get_temp::<egui::Rect>(id.with("sel-rect")))
        .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0);
    let anchor = if selected { selection.or(caret) } else { caret };
    let keys = [
        ("cut", Menu::Cut, selected),
        ("copy", Menu::Copy, selected),
        ("paste", Menu::Paste, true),
        ("select all", Menu::All, doc.buf.chars().count() > 0),
    ];
    // A small pill of keys, the size of Android's own toolbar, not a bar
    // across the screen. Each key is as wide as its word, so no word is cut.
    let key_width = |label: &str| (label.chars().count() as f32 * 5.6 + 18.0).max(34.0);
    let inner: f32 = keys.iter().map(|(label, _, _)| key_width(label)).sum::<f32>()
        + 2.0 * (keys.len() - 1) as f32;
    let height = 38.0;
    let width = (inner + 8.0).min(screen.width() - 16.0);
    // The lowest edge the popup may reach: above the keyboard or the bottom
    // bar, so a key is never covered.
    let floor = 6.0;
    let ceiling = (screen.height() - crate::ui_mobile::bottom_clearance() - 6.0).max(floor);
    // Above the selection, or under it when it sits at the top of the page.
    let (top, center) = match anchor {
        Some(rect) if rect.top() - height - 12.0 > floor => {
            (rect.top() - height - 10.0, rect.center().x)
        }
        Some(rect) => (rect.bottom() + 10.0, rect.center().x),
        None => (ceiling - height - 10.0, screen.center().x),
    };
    let left = (center - width * 0.5).clamp(8.0, (screen.width() - width - 8.0).max(8.0));
    let top = top.clamp(floor, (ceiling - height).max(floor));

    let mut action = None;
    egui::Area::new(egui::Id::new(("phone-copy-menu", id)))
        .fixed_pos(egui::pos2(left, top))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(theme::bg_elevated())
                .stroke(Stroke::new(1.0, theme::line_soft()))
                .rounding(theme::radius_floating())
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::symmetric(4.0, 3.0))
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for (label, key, on) in keys {
                            let cell = key_width(label);
                            if menu_cell(ui, cell, label, on).clicked() && on {
                                action = Some(key);
                            }
                        }
                    });
                });
        });

    if action.is_some() {
        ctx.data_mut(|data| {
            data.remove_temp::<bool>(id.with("phone-menu"));
            data.insert_temp(id.with("phone-menu-off"), true);
        });
    }
    match action {
        Some(Menu::Copy) => {
            let text = doc.buf[byte_at(&doc.buf, from)..byte_at(&doc.buf, to)].to_string();
            doc.error = if crate::clipboard::set_text(&text) {
                None
            } else {
                Some("could not write to the clipboard".to_string())
            };
        }
        Some(Menu::Cut) => {
            let (start, end) = (byte_at(&doc.buf, from), byte_at(&doc.buf, to));
            let text = doc.buf[start..end].to_string();
            if crate::clipboard::set_text(&text) {
                doc.buf.replace_range(start..end, "");
                place_selection(ctx, id, from, from);
                doc.mark_dirty();
                doc.error = None;
                ctx.request_repaint();
            } else {
                doc.error = Some("could not write to the clipboard".to_string());
            }
        }
        Some(Menu::Paste) => {
            paste_clipboard(ctx, id, vault, doc, &mut line, &mut column);
            doc.line = line;
            doc.column = column;
            // A menu key never opens the keyboard: choosing text is not typing.
            doc.refocus = false;
        }
        Some(Menu::All) => {
            let end = doc.buf.chars().count();
            place_selection(ctx, id, 0, end);
            doc.refocus = false;
            ctx.request_repaint();
        }
        None => {}
    }
}

/// One fingertip key of the phone copy menu.
fn menu_cell(ui: &mut egui::Ui, width: f32, label: &str, on: bool) -> egui::Response {
    // A key of the popup must not take the keyboard away from the note.
    let sense = egui::Sense {
        click: true,
        drag: false,
        focusable: false,
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 32.0), sense);
    if response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, egui::Rounding::same(6.0), theme::bg_active());
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, egui::Rounding::same(6.0), theme::bg_panel());
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        if on { theme::text() } else { theme::text_faint() },
    );
    response
}

/// Markdown the toolbar can write into the note.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Markup {
    Bold,
    Italic,
    Strike,
    Heading,
    Subheading,
    Bullet,
    Numbered,
    Task,
    Quote,
    Code,
    Fence,
    Link,
    Table,
}

impl Markup {
    /// Every tool, in reading order.
    const ALL: [Markup; 13] = [
        Markup::Bold,
        Markup::Italic,
        Markup::Strike,
        Markup::Heading,
        Markup::Subheading,
        Markup::Bullet,
        Markup::Numbered,
        Markup::Task,
        Markup::Quote,
        Markup::Code,
        Markup::Fence,
        Markup::Link,
        Markup::Table,
    ];

    fn label(self) -> &'static str {
        match self {
            Markup::Bold => "B",
            Markup::Italic => "I",
            Markup::Strike => "S",
            Markup::Heading => "H",
            Markup::Subheading => "H2",
            Markup::Bullet => "•",
            Markup::Numbered => "1.",
            Markup::Task => "[]",
            Markup::Quote => ">",
            Markup::Code => "`",
            Markup::Fence => "```",
            Markup::Link => "link",
            Markup::Table => "table",
        }
    }

    fn tooltip(self) -> &'static str {
        match self {
            Markup::Bold => "bold  **text**",
            Markup::Italic => "italic  *text*",
            Markup::Strike => "strikethrough  ~~text~~",
            Markup::Heading => "heading  # ",
            Markup::Subheading => "subheading  ## ",
            Markup::Bullet => "bullet list  - ",
            Markup::Numbered => "numbered list  1. ",
            Markup::Task => "task  - [ ] ",
            Markup::Quote => "quote  > ",
            Markup::Code => "inline code  `code`",
            Markup::Fence => "code block  ```",
            Markup::Link => "link  [text](url)",
            Markup::Table => "insert a table — then Tab and Enter edit it",
        }
    }
}

/// One toolbar cell, drawn in the mono face so the bar reads like markdown.
fn tool_button(ui: &mut egui::Ui, markup: Markup, compact: bool) -> egui::Response {
    let response = tool_cell(ui, markup.label(), compact);
    response.on_hover_text(markup.tooltip())
}

/// A cell of the formatting bar: a fingertip target on a phone, a small one
/// for a mouse pointer.
fn tool_cell(ui: &mut egui::Ui, label: &str, compact: bool) -> egui::Response {
    let width = if compact {
        (label.chars().count() as f32 * 8.0 + 16.0).max(36.0)
    } else {
        (label.chars().count() as f32 * 6.4 + 8.0).max(20.0)
    };
    let height = if compact { 36.0 } else { 18.0 };
    // A template key must not take the keyboard away from the note.
    let sense = egui::Sense {
        click: true,
        drag: false,
        focusable: false,
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    let down = response.is_pointer_button_down_on();
    if response.hovered() || down {
        ui.painter().rect_filled(
            rect,
            theme::radius_sm(),
            if down { theme::bg_active() } else { theme::bg_hover() },
        );
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::monospace(if compact { 12.0 } else { 10.0 }),
        if response.hovered() || down {
            theme::text()
        } else {
            theme::text_dim()
        },
    );
    response
}

/// The editor's selection as char offsets; a caret when nothing is selected.
fn selected_chars(
    ctx: &egui::Context,
    editor: egui::Id,
    buf: &str,
    line: usize,
    column: usize,
) -> (usize, usize) {
    if let Some(state) = egui::widgets::text_edit::TextEditState::load(ctx, editor) {
        if let Some(range) = state.cursor.char_range() {
            // Sorted: egui keeps the moving end first, and a selection can be
            // drawn in either direction.
            let (one, two) = (range.primary.index, range.secondary.index);
            return (one.min(two), one.max(two));
        }
    }
    let caret = char_at(buf, line, column);
    (caret, caret)
}

/// Write the markdown for `markup` at the selection (or caret), returning the
/// selection to keep, both as char offsets.
fn apply_markup(buf: &mut String, from: usize, to: usize, markup: Markup) -> (usize, usize) {
    let len = buf.chars().count();
    let from = from.min(len);
    let to = to.min(len).max(from);

    match markup {
        Markup::Bold => wrap(buf, from, to, "**"),
        Markup::Italic => wrap(buf, from, to, "*"),
        Markup::Strike => wrap(buf, from, to, "~~"),
        Markup::Code => wrap(buf, from, to, "`"),
        Markup::Link => link(buf, from, to),
        Markup::Fence => fence(buf, from),
        Markup::Table => table(buf, from),
        // A heading level is set, never taken away: a heading only disappears
        // when its marker is deleted by hand.
        Markup::Heading => prefix_lines(buf, from, to, "# ", false),
        Markup::Subheading => prefix_lines(buf, from, to, "## ", false),
        Markup::Bullet => prefix_lines(buf, from, to, "- ", true),
        Markup::Numbered => prefix_lines(buf, from, to, "1. ", true),
        Markup::Task => prefix_lines(buf, from, to, "- [ ] ", true),
        Markup::Quote => prefix_lines(buf, from, to, "> ", true),
    }
}

/// Byte offset of a char offset.
fn byte_of(buf: &str, chars: usize) -> usize {
    buf.char_indices()
        .nth(chars)
        .map(|(at, _)| at)
        .unwrap_or(buf.len())
}

/// Char offset of a line/column pair, counted the way the editor counts them.
fn char_at(buf: &str, line: usize, column: usize) -> usize {
    let mut chars = 0;
    for (index, part) in buf.split_inclusive('\n').enumerate() {
        if index + 1 >= line {
            break;
        }
        chars += part.chars().count();
    }
    chars
        + buf
            .chars()
            .skip(chars)
            .take(column.saturating_sub(1))
            .count()
}

/// Put `marker` on both sides of the selection; with no selection the caret
/// waits between the two markers.
fn wrap(buf: &mut String, from: usize, to: usize, marker: &str) -> (usize, usize) {
    let open = byte_of(buf, from);
    let close = byte_of(buf, to);
    buf.insert_str(close, marker);
    buf.insert_str(open, marker);
    let width = marker.chars().count();
    (from + width, to + width)
}

/// `[text](url)` around the selection, or with `text` selected when there is
/// none so typing replaces it.
fn link(buf: &mut String, from: usize, to: usize) -> (usize, usize) {
    let open = byte_of(buf, from);
    let close = byte_of(buf, to);
    let text = buf[open..close].to_string();
    if text.is_empty() {
        buf.insert_str(open, "[text](url)");
        (from + 1, from + 5)
    } else {
        let chars = text.chars().count();
        buf.replace_range(open..close, &format!("[{text}](url)"));
        (from + chars + 3, from + chars + 6)
    }
}

/// A fenced code block on its own line, the caret on the empty line inside.
fn fence(buf: &mut String, from: usize) -> (usize, usize) {
    let at = byte_of(buf, from);
    let line_start = buf[..at].rfind('\n').map(|index| index + 1).unwrap_or(0);
    let chars = buf[..line_start].chars().count();
    buf.insert_str(line_start, "```\n\n```\n");
    (chars + 4, chars + 4)
}

/// A two-column table on its own line, the first heading selected so typing
/// replaces the placeholder.
fn table(buf: &mut String, from: usize) -> (usize, usize) {
    let at = byte_of(buf, from);
    let line_start = buf[..at].rfind('\n').map(|index| index + 1).unwrap_or(0);
    let chars = buf[..line_start].chars().count();
    // Already padded, the way Obsidian writes one: a grid from the first frame.
    buf.insert_str(
        line_start,
        "| Column 1 | Column 2 |\n| -------- | -------- |\n|          |          |\n",
    );
    (chars + 2, chars + 10)
}

/// Add `prefix` to every line the selection touches. With `toggle`, a caret
/// line that already starts with it loses it again; headings pass `false` so a
/// click can only ever set the level.
fn prefix_lines(
    buf: &mut String,
    from: usize,
    to: usize,
    prefix: &str,
    toggle: bool,
) -> (usize, usize) {
    let first = byte_of(buf, from);
    let last = byte_of(buf, to);

    let first_start = buf[..first].rfind('\n').map(|index| index + 1).unwrap_or(0);
    let mut starts = vec![first_start];
    let mut cursor = first_start;
    while let Some(found) = buf[cursor..].find('\n') {
        let next = cursor + found + 1;
        if next > last {
            break;
        }
        starts.push(next);
        cursor = next;
    }

    let first_end = buf[first_start..]
        .find('\n')
        .map(|index| first_start + index)
        .unwrap_or(buf.len());
    let remove = toggle && buf[first_start..first_end].starts_with(prefix);

    let mut caret: Option<usize> = None;
    for start in starts.iter().rev() {
        let start = *start;
        let end = buf[start..]
            .find('\n')
            .map(|index| start + index)
            .unwrap_or(buf.len());

        let (has_prefix, existing) = {
            let line = &buf[start..end];
            (
                line.starts_with(prefix),
                if remove { 0 } else { existing_prefix(line) },
            )
        };
        let delta = if remove {
            if has_prefix {
                buf.replace_range(start..start + prefix.len(), "");
                -(prefix.len() as isize)
            } else {
                0
            }
        } else {
            buf.replace_range(start..start + existing, prefix);
            prefix.len() as isize - existing as isize
        };

        match caret {
            None => {
                let end = buf[start..]
                    .find('\n')
                    .map(|index| start + index)
                    .unwrap_or(buf.len());
                caret = Some(end);
            }
            Some(at) if at >= start => caret = Some((at as isize + delta).max(0) as usize),
            _ => {}
        }
    }

    let caret = buf[..caret.unwrap_or(first).min(buf.len())].chars().count();
    (caret, caret)
}

/// Length of the block marker a line already starts with (`# `, `- `, `1. `,
/// `- [ ] `, `> `), so a new one replaces it instead of stacking.
fn existing_prefix(line: &str) -> usize {
    if line.starts_with("- [ ] ") || line.starts_with("- [x] ") || line.starts_with("- [X] ") {
        return 6;
    }
    if line.starts_with("- ") || line.starts_with("* ") || line.starts_with("> ") {
        return 2;
    }
    let bytes = line.as_bytes();
    let mut hashes = 0;
    while hashes < bytes.len() && bytes[hashes] == b'#' {
        hashes += 1;
    }
    if hashes > 0 && hashes < bytes.len() && bytes[hashes] == b' ' {
        return hashes + 1;
    }
    let mut digits = 0;
    while digits < bytes.len() && bytes[digits].is_ascii_digit() {
        digits += 1;
    }
    if digits > 0 && line[digits..].starts_with(". ") {
        return digits + 2;
    }
    0
}

/// Files dropped on the window while the note is open become `assets/` entries
/// and are embedded at the caret.
fn embed_dropped(
    vault: &Vault,
    doc: &mut NoteDoc,
    line: &mut usize,
    column: &mut usize,
) -> bool {
    let dropped = std::mem::take(&mut doc.dropped);
    if dropped.is_empty() {
        return false;
    }

    let mut embeds = Vec::new();
    for path in dropped {
        if !ui_image::embeddable(&path) {
            doc.error = Some(format!("{} is not an image", ui_image::describe(&path)));
            continue;
        }
        match ui_image::import(vault.root(), &path) {
            Ok(relative) => embeds.push(relative),
            Err(err) => doc.error = Some(err),
        }
    }
    if embeds.is_empty() {
        return false;
    }

    if !insert_images(&mut doc.buf, line, column, embeds) {
        return false;
    }
    doc.mark_dirty();
    true
}

/// Embed already-imported assets at the caret, one image per line.
fn insert_images(
    buf: &mut String,
    line: &mut usize,
    column: &mut usize,
    assets: Vec<String>,
) -> bool {
    if assets.is_empty() {
        return false;
    }
    let markdown = assets
        .iter()
        .map(|asset| format!("![]({asset})"))
        .collect::<Vec<_>>()
        .join("\n");
    let (next_line, next_column) = insert_at(buf, *line, *column, &markdown);
    *line = next_line;
    *column = next_column;
    true
}

/// Copy the pictures a clipboard text names into `assets/` and embed them.
/// False when that text is not a list of image files.
fn paste_text_into(
    root: &Path,
    buf: &mut String,
    line: &mut usize,
    column: &mut usize,
    error: &mut Option<String>,
    text: &str,
) -> bool {
    let paths = ui_image::image_paths_in(text);
    if paths.is_empty() {
        return false;
    }

    let mut imported = Vec::new();
    for path in paths {
        match ui_image::import(root, &path) {
            Ok(relative) => imported.push(relative),
            Err(err) => {
                *error = Some(err);
                return false;
            }
        }
    }
    insert_images(buf, line, column, imported)
}

/// A picture on the clipboard, pasted while the editor has focus, becomes an
/// `assets/` file embedded at the caret. Text is left to the editor.
///
/// What one frame of input asks the editor to paste: the text of egui's paste
/// event and whether Ctrl+V (or Cmd+V) was pressed.
///
/// egui-winit handles Ctrl+V itself: when the clipboard holds text it turns the
/// key press into `Event::Paste` and swallows the key; when the clipboard holds
/// only a picture it produces no paste event at all. The key release still
/// reaches the app, so a released Ctrl+V is the trigger for image-only
/// clipboards.
fn paste_trigger(events: &[egui::Event]) -> (Option<String>, bool) {
    let mut text = None;
    let mut ctrl_v = false;
    for event in events {
        match event {
            egui::Event::Paste(found) => text = Some(found.clone()),
            egui::Event::Key {
                key: egui::Key::V,
                pressed,
                modifiers,
                ..
            } if modifiers.command && !modifiers.alt => {
                // Press is swallowed by egui-winit for an image-only clipboard;
                // release still arrives. Either one means Ctrl+V was pressed.
                let _ = pressed;
                ctrl_v = true;
            }
            _ => {}
        }
    }
    (text, ctrl_v)
}

/// Two triggers: a bitmap or a copied file path can arrive as a text paste (a
/// file manager copies the path), and a bitmap-only clipboard produces no paste
/// event at all, only the Ctrl+V key.
pub fn paste_at(
    ctx: &egui::Context,
    editor: egui::Id,
    root: &Path,
    buf: &mut String,
    line: &mut usize,
    column: &mut usize,
    error: &mut Option<String>,
) -> bool {
    let (paste_text, ctrl_v) = ctx.input(|input| paste_trigger(&input.events));
    if paste_text.is_none() && !ctrl_v {
        return false;
    }
    if !ctx.memory(|memory| memory.has_focus(editor)) {
        return false;
    }

    // A copied file arrives as text (its path or a `file://` URI list); the
    // editor must not also paste that text once the picture is embedded. A
    // copied picture with text beside it (a browser image URL or a phone
    // content URI) still wins: the pixels are what the user copied.
    let now = ctx.input(|input| input.time);
    let marker = editor.with("image-paste-from-text");
    if let Some(text) = paste_text {
        // This Ctrl+V gesture already produced a paste event. Mark it before
        // anything else, so the key release that follows never runs the
        // image path (or reports "no image") after an ordinary text paste.
        ctx.data_mut(|data| {
            data.insert_temp(marker, now);
        });
        if paste_text_into(root, buf, line, column, error, &text) {
            ctx.input_mut(|input| {
                input
                    .events
                    .retain(|event| !matches!(event, egui::Event::Paste(_)));
            });
            return true;
        }
        if let Some(picture) = ui_image::clipboard_picture()
            .or_else(|| ui_image::picture_from_text(&text))
        {
            match ui_image::save_pasted(root, &picture) {
                Ok(relative) => {
                    ctx.input_mut(|input| {
                        input
                            .events
                            .retain(|event| !matches!(event, egui::Event::Paste(_)));
                    });
                    return insert_images(buf, line, column, vec![relative]);
                }
                Err(err) => {
                    *error = Some(err);
                    return false;
                }
            }
        }
        // A phone copies a picture as a `content://` URI. Never paste that as
        // plain text when the picture could not be read; say what happened.
        if text.trim().starts_with("content://") {
            ctx.input_mut(|input| {
                input
                    .events
                    .retain(|event| !matches!(event, egui::Event::Paste(_)));
            });
            *error = Some("Could not read the image on the clipboard".to_string());
        }
        return false;
    }

    // The release of a Ctrl+V whose press already produced a paste event: the
    // gesture is done. Skip it, or every text paste would look for an image.
    if ctx
        .data(|data| data.get_temp::<f64>(marker))
        .is_some_and(|at| now - at < 0.35)
    {
        return false;
    }

    // Copied image files from a file manager: the paste event may never arrive
    // because the clipboard holds only `text/uri-list`.
    let mut file_lines = String::new();
    for path in crate::clipboard::get_files() {
        if ui_image::embeddable(&path) {
            file_lines.push_str(&path.display().to_string());
            file_lines.push('\n');
        }
    }
    if !file_lines.is_empty()
        && paste_text_into(root, buf, line, column, error, &file_lines)
    {
        return true;
    }

    // A picture may be pixels, a file list, HTML with a `data:image` URI or a
    // local `<img src>`, or any image MIME type the desktop offered.
    let html = crate::clipboard::get_html().unwrap_or_default();
    let plain = crate::clipboard::get_text().unwrap_or_default();
    if let Some(picture) = ui_image::clipboard_picture()
        .or_else(|| ui_image::picture_from_text(&html))
        .or_else(|| ui_image::picture_from_text(&plain))
    {
        return match ui_image::save_pasted(root, &picture) {
            Ok(relative) => insert_images(buf, line, column, vec![relative]),
            Err(err) => {
                *error = Some(err);
                false
            }
        };
    }
    if plain.trim().starts_with("content://") {
        *error = Some("Could not read the image on the clipboard".to_string());
    }
    false
}

/// Paste the system clipboard at the caret, replacing a selection. Text that
/// names image files embeds them as pictures, as on the desktop.
fn paste_clipboard(
    ctx: &egui::Context,
    editor: egui::Id,
    vault: &Vault,
    doc: &mut NoteDoc,
    line: &mut usize,
    column: &mut usize,
) {
    let text = crate::clipboard::get_text();
    if let Some(text) = text.as_deref() {
        if !text.is_empty()
            && paste_text_into(vault.root(), &mut doc.buf, line, column, &mut doc.error, text)
        {
            doc.mark_dirty();
            place_caret(ctx, editor, &doc.buf, *line, *column);
            ctx.request_repaint();
            return;
        }
    }
    // Copied image files, then any picture on the clipboard (pixels, any image
    // MIME type, a phone content URI, or a `data:image` URI in HTML or text).
    let mut file_lines = String::new();
    for path in crate::clipboard::get_files() {
        if ui_image::embeddable(&path) {
            file_lines.push_str(&path.display().to_string());
            file_lines.push('\n');
        }
    }
    if !file_lines.is_empty()
        && paste_text_into(vault.root(), &mut doc.buf, line, column, &mut doc.error, &file_lines)
    {
        doc.mark_dirty();
        place_caret(ctx, editor, &doc.buf, *line, *column);
        ctx.request_repaint();
        return;
    }
    let html = crate::clipboard::get_html().unwrap_or_default();
    if let Some(picture) = ui_image::clipboard_picture()
        .or_else(|| ui_image::picture_from_text(&html))
        .or_else(|| text.as_deref().and_then(ui_image::picture_from_text))
    {
        match ui_image::save_pasted(vault.root(), &picture) {
            Ok(relative) => {
                if insert_images(&mut doc.buf, line, column, vec![relative]) {
                    doc.mark_dirty();
                    place_caret(ctx, editor, &doc.buf, *line, *column);
                    ctx.request_repaint();
                    return;
                }
            }
            Err(err) => {
                doc.error = Some(err);
                return;
            }
        }
    }
    let Some(text) = text else {
        doc.error = Some("the clipboard is empty".to_string());
        return;
    };
    if text.is_empty() {
        return;
    }
    if text.trim().starts_with("content://") {
        doc.error = Some("Could not read the image on the clipboard".to_string());
        return;
    }

    let (from, to) = selected_chars(ctx, editor, &doc.buf, *line, *column);
    let (from_byte, to_byte) = (byte_at(&doc.buf, from), byte_at(&doc.buf, to));
    doc.buf.replace_range(from_byte..to_byte, &text);
    let caret = from + text.chars().count();
    place_selection(ctx, editor, caret, caret);
    doc.mark_dirty();
    doc.refocus = true;
    ctx.request_repaint();
}

/// The byte offset of a char offset.
fn byte_at(buf: &str, chars: usize) -> usize {
    buf.char_indices()
        .nth(chars)
        .map(|(index, _)| index)
        .unwrap_or(buf.len())
}

/// Move the editor caret to `line`/`column`, so a block just inserted at the
/// caret is left behind and draws itself instead of opening as source.
pub(crate) fn place_caret(
    ctx: &egui::Context,
    editor: egui::Id,
    buf: &str,
    line: usize,
    column: usize,
) {
    let mut bytes = 0usize;
    for part in buf.split_inclusive('\n').take(line.saturating_sub(1)) {
        bytes += part.len();
    }
    let chars = buf[..bytes.min(buf.len())].chars().count()
        + buf[bytes.min(buf.len())..]
            .chars()
            .take(column.saturating_sub(1))
            .count();

    place_selection(ctx, editor, chars, chars);
}

/// Select `from..to` (char offsets) in the editor: the caret when they match.
fn place_selection(ctx: &egui::Context, editor: egui::Id, from: usize, to: usize) {
    let mut state = egui::widgets::text_edit::TextEditState::load(ctx, editor).unwrap_or_default();
    let (from, to) = (from.min(to), from.max(to));
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
        egui::text::CCursor::new(from),
        egui::text::CCursor::new(to),
    )));
    state.store(ctx, editor);
}

/// Insert `text` as its own block at the caret, returning the caret after it.
fn insert_at(buf: &mut String, line: usize, column: usize, text: &str) -> (usize, usize) {
    let mut offset = 0usize;
    for (index, current) in buf.split_inclusive('\n').enumerate() {
        if index + 1 >= line {
            break;
        }
        offset += current.len();
    }
    let mut into_line = 0usize;
    for ch in buf[offset..].chars().take(column.saturating_sub(1)) {
        into_line += ch.len_utf8();
    }

    let at = (offset + into_line).min(buf.len());
    let block = if at == 0 || buf[..at].ends_with('\n') {
        format!("{text}\n")
    } else {
        format!("\n{text}\n")
    };
    let added_lines = block.matches('\n').count();
    buf.insert_str(at, &block);
    (line + added_lines, 1)
}

/// Editing a markdown table in place, the way Obsidian does: Tab and Enter
/// move through the grid, and a strip of controls changes its shape.
mod tables {
    use super::*;

    /// A markdown table: the lines it covers, the rows that hold words and the
    /// number of columns its header declares.
    struct Table {
        /// 0-based index of its first line.
        first: usize,
        /// 0-based index one past its last line.
        end: usize,
        /// Line indices of the header and body rows; the `---` rule is not one.
        rows: Vec<usize>,
        columns: usize,
    }

    /// How a column's cells sit against its edges, written into the rule line as
    /// `:---`, `:---:` or `---:`.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) enum Align {
        None,
        Left,
        Center,
        Right,
    }

    /// What a control or key asks the table to do.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) enum Op {
        AddRow,
        RemoveRow,
        AddColumn,
        RemoveColumn,
        Align(Align),
        RemoveTable,
        /// Tab: the next cell, starting a row after the last one.
        Next,
        /// Shift+Tab: the cell before.
        Previous,
        /// Enter: the cell below; a new row when already on the last one.
        Down,
    }

    /// Byte ranges of the buffer's lines, without their newlines.
    fn line_spans(buf: &str) -> Vec<(usize, usize)> {
        let mut spans = Vec::new();
        let mut start = 0;
        for (index, byte) in buf.bytes().enumerate() {
            if byte == b'\n' {
                spans.push((start, index));
                start = index + 1;
            }
        }
        spans.push((start, buf.len()));
        spans
    }

    fn is_row(line: &str) -> bool {
        let text = line.trim();
        text.starts_with('|') && text.ends_with('|') && text.matches('|').count() >= 2
    }

    fn is_rule(line: &str) -> bool {
        let text = line.trim();
        is_row(text)
            && text
                .chars()
                .all(|ch| matches!(ch, '|' | '-' | ':' | ' '))
            && text.contains('-')
    }

    /// The table holding `line` (0-based), when that line is one of its rows.
    fn at(buf: &str, line: usize) -> Option<Table> {
        let spans = line_spans(buf);
        if line >= spans.len() {
            return None;
        }
        let text = |index: usize| &buf[spans[index].0..spans[index].1];
        if !is_row(text(line)) {
            return None;
        }

        let mut first = line;
        while first > 0 && is_row(text(first - 1)) {
            first -= 1;
        }
        let mut end = line + 1;
        while end < spans.len() && is_row(text(end)) {
            end += 1;
        }

        let rows: Vec<usize> = (first..end).filter(|index| !is_rule(text(*index))).collect();
        let columns = rows
            .first()
            .map(|index| cells(text(*index)).len())
            .unwrap_or(0);
        if columns == 0 {
            return None;
        }
        Some(Table {
            first,
            end,
            rows,
            columns,
        })
    }

    /// How many rows and columns the table around `line` has, for the strip.
    pub(super) fn shape(buf: &str, line: usize) -> Option<(usize, usize)> {
        at(buf, line).map(|table| (table.rows.len(), table.columns))
    }

    /// First line (0-based) of the table that holds `byte`, if any. Used to spot
    /// the moment the caret leaves a table, so it can be lined up then.
    pub(super) fn table_line(buf: &str, byte: usize) -> Option<usize> {
        let byte = byte.min(buf.len());
        let line = buf[..byte].bytes().filter(|b| *b == b'\n').count();
        at(buf, line).map(|table| table.first)
    }

    /// The byte ranges of a row's cell contents, without the padding spaces.
    fn cells(line: &str) -> Vec<(usize, usize)> {
        let pipes: Vec<usize> = line
            .char_indices()
            .filter(|(_, ch)| *ch == '|')
            .map(|(index, _)| index)
            .collect();
        let mut out = Vec::new();
        for pair in pipes.windows(2) {
            let (begin, end) = (pair[0] + 1, pair[1]);
            let cell = &line[begin..end];
            let lead = cell.len() - cell.trim_start().len();
            let trail = cell.len() - cell.trim_end().len();
            let mut start = begin + lead;
            let mut stop = end.saturating_sub(trail);
            if start > stop {
                // An empty cell: the caret belongs in the middle of its spaces.
                start = begin + cell.len() / 2;
                stop = start;
            }
            out.push((start, stop));
        }
        out
    }

    /// Which cell of `line` holds `byte`.
    fn cell_at(line: &str, byte: usize) -> usize {
        let spans = cells(line);
        for (index, (start, end)) in spans.iter().enumerate() {
            if byte <= *end && (byte >= *start || index == 0) {
                return index;
            }
        }
        spans.len().saturating_sub(1)
    }

    /// Where the caret goes in a cell: the end of its words, or the middle of
    /// an empty one.
    fn cell_start(line: &str, cell: usize) -> usize {
        cells(line)
            .get(cell)
            .map(|(_, end)| *end)
            .unwrap_or_else(|| line.trim_end().len())
    }

    fn empty_row(columns: usize) -> String {
        format!("|{}", "  |".repeat(columns))
    }

    /// The alignment a rule cell asks for.
    fn align_of(cell: &str) -> Align {
        let text = cell.trim();
        match (text.starts_with(':'), text.ends_with(':')) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            (false, false) => Align::None,
        }
    }

    /// A rule cell wide enough for its column, keeping the alignment markers.
    fn rule_cell(align: Align, width: usize) -> String {
        let width = width.max(3);
        match align {
            Align::None => "-".repeat(width),
            Align::Left => format!(":{}", "-".repeat(width - 1)),
            Align::Right => format!("{}:", "-".repeat(width - 1)),
            Align::Center => format!(":{}:", "-".repeat(width - 2)),
        }
    }

    /// Write the markdown for one table edit, returning the caret's new byte
    /// offset. `None` when the caret is not in a table.
    fn edit(buf: &mut String, caret: usize, op: Op) -> Option<usize> {
        let caret = caret.min(buf.len());
        let spans = line_spans(buf);
        let line = buf[..caret].bytes().filter(|byte| *byte == b'\n').count();
        let table = at(buf, line)?;

        let mut lines: Vec<String> = spans[table.first..table.end]
            .iter()
            .map(|(start, end)| buf[*start..*end].to_string())
            .collect();
        let in_line = caret.saturating_sub(spans[line].0);
        let row_line = line - table.first;
        let row = table.rows.iter().position(|index| *index == line);
        let cell = cell_at(&lines[row_line], in_line);
        let columns = table.columns;
        let mut target_line = row_line;
        let mut target_cell = cell;

        match op {
            Op::AddRow => {
                let row = row.unwrap_or(0);
                let mut at_line = table.rows[row] - table.first + 1;
                if at_line < lines.len() && is_rule(&lines[at_line]) {
                    at_line += 1;
                }
                lines.insert(at_line, empty_row(columns));
                target_line = at_line;
                target_cell = cell;
            }
            Op::RemoveRow => {
                let row = row.unwrap_or(0);
                if table.rows.len() <= 1 {
                    lines.clear();
                } else {
                    let at_line = table.rows[row] - table.first;
                    lines.remove(at_line);
                    let mut target = at_line.saturating_sub(1);
                    while target + 1 < lines.len() && is_rule(&lines[target]) {
                        target += 1;
                    }
                    target_line = target;
                }
            }
            Op::AddColumn => {
                for text in lines.iter_mut() {
                    if !is_row(text) {
                        continue;
                    }
                    let rule = is_rule(text);
                    let mut parts: Vec<String> = text.split('|').map(str::to_string).collect();
                    let at_part = (cell + 2).min(parts.len().saturating_sub(1));
                    parts.insert(
                        at_part,
                        if rule {
                            " --- ".to_string()
                        } else {
                            "  ".to_string()
                        },
                    );
                    *text = parts.join("|");
                }
                target_cell = (cell + 1).min(columns);
            }
            Op::RemoveColumn => {
                if columns <= 1 {
                    lines.clear();
                } else {
                    for text in lines.iter_mut() {
                        if !is_row(text) {
                            continue;
                        }
                        let mut parts: Vec<String> = text.split('|').map(str::to_string).collect();
                        let at_part = cell + 1;
                        if at_part + 1 < parts.len() {
                            parts.remove(at_part);
                        } else if parts.len() >= 3 {
                            let last = parts.len() - 2;
                            parts.remove(last);
                        }
                        *text = parts.join("|");
                    }
                    target_cell = cell.min(columns - 2);
                }
            }
            Op::Align(align) => {
                // The rule line carries the column's alignment.
                if let Some(rule) = (0..lines.len()).find(|index| is_rule(&lines[*index])) {
                    let mut parts: Vec<String> = lines[rule].split('|').map(str::to_string).collect();
                    let at_part = cell + 1;
                    if at_part + 1 < parts.len() {
                        let width = parts[at_part].trim().trim_matches(':').len().max(3);
                        parts[at_part] = format!(" {} ", rule_cell(align, width));
                        lines[rule] = parts.join("|");
                    }
                }
            }
            Op::RemoveTable => lines.clear(),
            Op::Next => {
                if cell + 1 < columns {
                    target_cell = cell + 1;
                } else {
                    let found = (row_line + 1..lines.len()).find(|index| !is_rule(&lines[*index]));
                    match found {
                        Some(index) => {
                            target_line = index;
                            target_cell = 0;
                        }
                        None => {
                            lines.push(empty_row(columns));
                            target_line = lines.len() - 1;
                            target_cell = 0;
                        }
                    }
                }
            }
            Op::Previous => {
                if cell > 0 {
                    target_cell = cell - 1;
                } else if let Some(index) =
                    (0..row_line).rev().find(|index| !is_rule(&lines[*index]))
                {
                    target_line = index;
                    target_cell = columns - 1;
                }
            }
            Op::Down => {
                let below = (row_line + 1..lines.len()).find(|index| !is_rule(&lines[*index]));
                match below {
                    Some(index) => target_line = index,
                    None => {
                        lines.push(empty_row(columns));
                        target_line = lines.len() - 1;
                        target_cell = cell;
                    }
                }
            }
        }

        let start = spans[table.first].0;
        let end = spans[table.end - 1].1;
        if lines.is_empty() {
            let mut cut = end;
            if buf[cut..].starts_with('\n') {
                cut += 1;
            }
            buf.replace_range(start..cut, "");
            return Some(start);
        }

        let joined = lines.join("\n");
        buf.replace_range(start..end, &joined);
        let offset: usize = lines[..target_line]
            .iter()
            .map(|line| line.len() + 1)
            .sum();
        Some(start + offset + cell_start(&lines[target_line], target_cell))
    }

    /// Obsidian keeps a table looking like a grid: every cell padded to the
    /// widest one in its column, every pipe in line, the rule as wide as the
    /// column. Rewrite the table around `caret` (a byte offset) when it is
    /// ragged, returning the caret's new byte offset in the same cell. `None`
    /// when the caret is not in a table, or the table already lines up.
    pub(super) fn tidy(buf: &mut String, caret: usize) -> Option<usize> {
        let caret = caret.min(buf.len());
        let spans = line_spans(buf);
        let line = buf[..caret].bytes().filter(|byte| *byte == b'\n').count();
        let table = at(buf, line)?;
        // An escaped pipe is cell text, not a border: leave that table exactly
        // as it was written rather than splitting the cell in two.
        if (table.first..table.end).any(|index| buf[spans[index].0..spans[index].1].contains("\\|")) {
            return None;
        }

        let row_line = line - table.first;
        let (cell, inside) = {
            let text = &buf[spans[line].0..spans[line].1];
            let in_line = caret - spans[line].0;
            let cell = cell_at(text, in_line);
            let (start, end) = *cells(text).get(cell)?;
            (cell, in_line.saturating_sub(start).min(end - start))
        };

        let mut rows: Vec<String> = (table.first..table.end)
            .map(|index| buf[spans[index].0..spans[index].1].to_string())
            .collect();

        let mut widths = vec![3usize; table.columns];
        for text in &rows {
            if is_rule(text) {
                continue;
            }
            for (index, (start, end)) in cells(text).into_iter().enumerate().take(table.columns) {
                widths[index] = widths[index].max(text[start..end].chars().count());
            }
        }

        let mut changed = false;
        for text in rows.iter_mut() {
            let formatted = if is_rule(text) {
                let aligns: Vec<Align> = cells(text)
                    .into_iter()
                    .map(|(start, end)| align_of(&text[start..end]))
                    .collect();
                let mut out = String::from("|");
                for index in 0..table.columns {
                    out.push(' ');
                    out.push_str(&rule_cell(
                        aligns.get(index).copied().unwrap_or(Align::None),
                        widths[index],
                    ));
                    out.push_str(" |");
                }
                out
            } else {
                let parts: Vec<&str> = cells(text)
                    .into_iter()
                    .map(|(start, end)| &text[start..end])
                    .collect();
                let mut out = String::from("|");
                for index in 0..table.columns {
                    let part = parts.get(index).copied().unwrap_or("");
                    out.push(' ');
                    out.push_str(part);
                    out.push_str(&" ".repeat(widths[index].saturating_sub(part.chars().count())));
                    out.push_str(" |");
                }
                out
            };
            if formatted != *text {
                *text = formatted;
                changed = true;
            }
        }
        if !changed {
            return None;
        }

        let start = spans[table.first].0;
        let end = spans[table.end - 1].1;
        buf.replace_range(start..end, &rows.join("\n"));

        let offset: usize = rows[..row_line].iter().map(|text| text.len() + 1).sum();
        let cell_start = cells(&rows[row_line])
            .get(cell)
            .map(|(start, _)| *start)
            .unwrap_or(0);
        Some(start + offset + cell_start + inside)
    }

    /// Take Tab or Enter out of this frame's input when the caret (a char
    /// offset) is in a table, so the editor does not also insert a tab or a
    /// line break.
    pub(super) fn take_key(ctx: &egui::Context, buf: &str, caret: usize) -> Option<Op> {
        let byte = byte_of(buf, caret);
        let line = buf[..byte].bytes().filter(|byte| *byte == b'\n').count();
        let table = at(buf, line)?;
        if !table.rows.contains(&line) {
            return None;
        }

        let mut op = None;
        ctx.input_mut(|input| {
            let mut kept = Vec::with_capacity(input.events.len());
            for event in input.events.drain(..) {
                let asked = match event {
                    egui::Event::Key {
                        key: egui::Key::Tab,
                        pressed: true,
                        modifiers,
                        ..
                    } if !modifiers.command && !modifiers.alt => Some(if modifiers.shift {
                        Op::Previous
                    } else {
                        Op::Next
                    }),
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        pressed: true,
                        modifiers,
                        ..
                    } if !modifiers.command && !modifiers.shift && !modifiers.alt => {
                        Some(Op::Down)
                    }
                    _ => None,
                };
                match asked {
                    Some(kind) => op = Some(kind),
                    None => kept.push(event),
                }
            }
            input.events = kept;
        });
        op
    }

    /// Drag-to-resize: set the table starting on `first` (0-based) to `rows` by
    /// `columns`, adding and dropping rows at the bottom and columns on the
    /// right. Returns the caret's new byte offset.
    pub(super) fn resize(
        buf: &mut String,
        first: usize,
        rows: usize,
        columns: usize,
    ) -> Option<usize> {
        let rows = rows.max(1);
        let columns = columns.max(1);
        let mut caret = None;
        for _ in 0..256 {
            let table = at(buf, first)?;
            if table.rows.len() == rows && table.columns == columns {
                return caret;
            }
            let spans = line_spans(buf);
            let last = *table.rows.last()?;
            let (start, end) = spans[last];
            let cell = cell_start(&buf[start..end], table.columns.saturating_sub(1));
            let op = if table.rows.len() < rows {
                Op::AddRow
            } else if table.rows.len() > rows {
                Op::RemoveRow
            } else if table.columns < columns {
                Op::AddColumn
            } else {
                Op::RemoveColumn
            };
            caret = Some(edit(buf, start + cell, op)?);
        }
        caret
    }

    /// Apply a grip drag: resize the table and leave the caret in it.
    pub(super) fn apply_resize(
        ctx: &egui::Context,
        editor: egui::Id,
        doc: &mut NoteDoc,
        first: usize,
        rows: usize,
        columns: usize,
    ) {
        let before = doc.buf.clone();
        let Some(at) = resize(&mut doc.buf, first, rows, columns) else {
            return;
        };
        if doc.buf == before {
            return;
        }
        let caret = doc.buf[..at.min(doc.buf.len())].chars().count();
        place_selection(ctx, editor, caret, caret);
        doc.mark_dirty();
        doc.refocus = true;
        ctx.request_repaint();
    }

    /// Run one table edit on the note, moving the caret into the new cell.
    pub(super) fn apply(
        ctx: &egui::Context,
        editor: egui::Id,
        doc: &mut NoteDoc,
        op: Op,
        line: usize,
        column: usize,
    ) {
        let (from, to) = selected_chars(ctx, editor, &doc.buf, line, column);
        if from != to {
            return;
        }
        let caret = byte_of(&doc.buf, from);
        let Some(at) = edit(&mut doc.buf, caret, op) else {
            return;
        };
        let caret = doc.buf[..at.min(doc.buf.len())].chars().count();
        place_selection(ctx, editor, caret, caret);
        doc.mark_dirty();
        doc.refocus = true;
        ctx.request_repaint();
    }

    /// The strip of table controls shown while the caret is inside a table.
    pub(super) fn bar(ui: &mut egui::Ui, rows: usize, columns: usize) -> Option<Op> {
        let mut picked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui_kit::meta(ui, format!("table {rows}x{columns}"));
            ui.add_space(6.0);
            for (label, op, hint) in [
                ("+ row", Op::AddRow, "add a row below"),
                ("- row", Op::RemoveRow, "delete this row"),
                ("+ col", Op::AddColumn, "add a column to the right"),
                ("- col", Op::RemoveColumn, "delete this column"),
                ("L", Op::Align(Align::Left), "align this column left"),
                ("C", Op::Align(Align::Center), "align this column centered"),
                ("R", Op::Align(Align::Right), "align this column right"),
                ("remove", Op::RemoveTable, "delete the whole table"),
            ] {
                if tool_cell(ui, label, false).on_hover_text(hint).clicked() {
                    picked = Some(op);
                }
            }
            ui.add_space(6.0);
            ui_kit::meta(ui, "drag the corner grip for rows and columns");
        });
        picked
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn caret_in(buf: &str, line: usize, column: usize) -> usize {
            byte_of(buf, char_at(buf, line, column))
        }

        #[test]
        fn a_row_is_added_below_the_caret() {
            let mut buf = "| a | b |\n| --- | --- |\n| 1 | 2 |\n".to_string();
            let caret = caret_in(&buf, 3, 3);
            let at = edit(&mut buf, caret, Op::AddRow).expect("a new row");
            assert_eq!(buf, "| a | b |\n| --- | --- |\n| 1 | 2 |\n|  |  |\n");
            assert!(at > caret, "the caret moves into the new row");
            assert!(buf[at..].starts_with(" |"), "the caret is inside the new cell");
        }

        #[test]
        fn enter_on_the_header_puts_the_row_under_the_rule() {
            let mut buf = "| a | b |\n| --- | --- |\n".to_string();
            let caret = caret_in(&buf, 1, 3);
            edit(&mut buf, caret, Op::AddRow).expect("a new row");
            assert_eq!(buf, "| a | b |\n| --- | --- |\n|  |  |\n");
        }

        #[test]
        fn enter_goes_down_and_only_adds_a_row_after_the_last() {
            let mut buf = "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n".to_string();
            let caret = caret_in(&buf, 3, 3);
            let at = edit(&mut buf, caret, Op::Down).expect("the cell below");
            assert_eq!(
                buf,
                "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n",
                "Enter moves, it does not add"
            );
            assert!(buf[..at].ends_with("| 3"), "the caret is in the cell below: {buf:?}");

            let caret = caret_in(&buf, 4, 3);
            edit(&mut buf, caret, Op::Down).expect("a new last row");
            assert!(buf.ends_with("|  |  |\n"), "{buf:?}");
        }

        #[test]
        fn a_column_is_added_to_the_right_and_taken_away() {
            let mut buf = "| a | b |\n| --- | --- |\n| 1 | 2 |\n".to_string();
            let caret = caret_in(&buf, 3, 3);
            edit(&mut buf, caret, Op::AddColumn).expect("a column");
            assert_eq!(buf, "| a |  | b |\n| --- | --- | --- |\n| 1 |  | 2 |\n");

            let caret = caret_in(&buf, 3, 3);
            edit(&mut buf, caret, Op::RemoveColumn).expect("a narrower table");
            assert_eq!(buf, "|  | b |\n| --- | --- |\n|  | 2 |\n");
        }

        #[test]
        fn tab_walks_the_cells_and_starts_a_new_row_at_the_end() {
            let mut buf = "| a | b |\n| --- | --- |\n| 1 | 2 |\n".to_string();
            let caret = caret_in(&buf, 3, 3);
            let at = edit(&mut buf, caret, Op::Next).expect("the next cell");
            assert_eq!(&buf[..at], "| a | b |\n| --- | --- |\n| 1 | 2");

            let at = edit(&mut buf, at, Op::Next).expect("a new row");
            assert!(buf.ends_with("|  |  |\n"), "{buf:?}");
            assert!(at < buf.len());
        }

        #[test]
        fn removing_the_table_takes_its_lines_and_nothing_else() {
            let mut buf = "before\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\nafter".to_string();
            let caret = caret_in(&buf, 3, 3);
            let at = edit(&mut buf, caret, Op::RemoveTable).expect("removed");
            assert_eq!(buf, "before\n\nafter");
            assert_eq!(at, "before\n\n".len(), "the caret sits where the table was");
        }

        #[test]
        fn a_drag_resizes_the_table_in_both_directions() {
            let mut buf = "before\n| a | b |\n| --- | --- |\n| 1 | 2 |\nafter".to_string();
            let at = resize(&mut buf, 1, 4, 3).expect("a bigger table");
            assert_eq!(
                buf,
                "before\n| a | b |  |\n| --- | --- | --- |\n| 1 | 2 |  |\n|  |  |  |\n|  |  |  |\nafter"
            );
            assert!(at < buf.len(), "the caret lands in the table");

            resize(&mut buf, 1, 1, 1).expect("a smaller table");
            // The header keeps its rule; a table without one is not a table.
            assert_eq!(buf, "before\n| a |\n| --- |\nafter");
        }

        #[test]
        fn a_ragged_table_is_padded_into_a_grid() {
            let mut buf = "| a | b |\n| --- | --- |\n| longer | 2 |\n".to_string();
            let caret = caret_in(&buf, 3, 3);
            tidy(&mut buf, caret).expect("the table is rewritten");
            assert_eq!(
                buf,
                "| a      | b   |\n| ------ | --- |\n| longer | 2   |\n"
            );
        }

        #[test]
        fn a_long_cell_widens_its_own_column_and_keeps_the_caret() {
            // A cell longer than the editor is wide still lines up: the table
            // grows past the edge instead of coming apart.
            let long = "this sentence is long enough to run past the edge of the editor";
            let mut buf = format!("| a | b |\n| --- | --- |\n| {long} | 2 |\n");
            let caret = caret_in(&buf, 3, 3);
            let at = tidy(&mut buf, caret).expect("padded");
            let width = long.chars().count();
            assert_eq!(
                buf,
                format!(
                    "| a{} | b   |\n| {} | --- |\n| {long} | 2   |\n",
                    " ".repeat(width - 1),
                    "-".repeat(width)
                )
            );
            assert!(
                buf[at..].starts_with("this sentence"),
                "the caret stays on the same character: {buf:?}"
            );
            assert!(tidy(&mut buf, at).is_none(), "the long table is left alone");
        }

        #[test]
        fn tidying_keeps_the_caret_on_the_same_character() {
            let mut buf = "| a | b |\n| --- | --- |\n| longer | 2 |\n".to_string();
            let caret = caret_in(&buf, 3, 5);
            let before = buf[caret..].chars().next();
            let at = tidy(&mut buf, caret).expect("rewritten");
            assert_eq!(buf[at..].chars().next(), before, "caret: {buf:?}");
        }

        #[test]
        fn a_tidy_table_is_left_alone() {
            let mut buf = "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n".to_string();
            let caret = caret_in(&buf, 3, 3);
            assert!(tidy(&mut buf, caret).is_none());
            assert_eq!(buf, "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n");
        }

        #[test]
        fn aligning_a_column_writes_the_rule_and_survives_tidying() {
            let mut buf = "| aa | bb |\n| --- | --- |\n| 1 | 2 |\n".to_string();
            let caret = caret_in(&buf, 3, 3);
            edit(&mut buf, caret, Op::Align(Align::Center)).expect("aligned");
            assert_eq!(buf, "| aa | bb |\n| :-: | --- |\n| 1 | 2 |\n");

            let caret = caret_in(&buf, 3, 3);
            tidy(&mut buf, caret).expect("tidied");
            assert_eq!(buf, "| aa  | bb  |\n| :-: | --- |\n| 1   | 2   |\n");
        }

        #[test]
        fn tidying_does_not_touch_text_outside_a_table() {
            let mut buf = "just words\nand more".to_string();
            assert!(tidy(&mut buf, 3).is_none());
            assert_eq!(buf, "just words\nand more");
        }

        #[test]
        fn a_drag_leaves_a_table_it_cannot_resize_alone() {
            let mut buf = "just words".to_string();
            assert!(resize(&mut buf, 0, 3, 3).is_none());
            assert_eq!(buf, "just words");
        }

        #[test]
        fn a_table_at_the_end_of_a_note_needs_no_trailing_newline() {            let mut buf = "| a | b |\n| --- | --- |\n| 1 | 2 |".to_string();
            let caret = caret_in(&buf, 3, 3);
            edit(&mut buf, caret, Op::AddRow).expect("a new row");
            assert!(buf.ends_with("|  |  |"), "{buf:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserting_puts_the_image_on_its_own_line() {
        let mut buf = "# Note\n\ntext".to_string();
        let (line, column) = insert_at(&mut buf, 3, 1, "![](assets/a.png)");
        assert_eq!(buf, "# Note\n\n![](assets/a.png)\ntext");
        assert_eq!((line, column), (4, 1));
    }

    #[test]
    fn pasting_a_picture_path_embeds_a_picture_block() {
        let root = std::env::temp_dir().join(format!("delta-note-paste-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("temp vault");

        let outside = root.join("pasted file8.png");
        image::RgbaImage::from_pixel(4, 3, image::Rgba([9, 9, 9, 255]))
            .save(&outside)
            .expect("write picture");

        let mut doc = NoteDoc {
            path: root.join("notes/Test.md"),
            buf: "# Test\n".to_string(),
            saved: "# Test\n".to_string(),
            error: None,
            dirty_since: None,
            line: 2,
            column: 1,
            line2: 1,
            column2: 1,
            dropped: Vec::new(),
            refocus: false,
            find: None,
            open_link: None,
        };

        let uri = format!("file://{}\r\n", outside.to_string_lossy().replace(' ', "%20"));
        assert!(
            paste_text_into(
                &root,
                &mut doc.buf,
                &mut doc.line,
                &mut doc.column,
                &mut doc.error,
                &uri
            ),
            "a URI list ending with a newline is a picture paste"
        );
        doc.mark_dirty();
        assert_eq!(doc.buf, "# Test\n![](assets/pasted file8.png)\n");
        assert!(doc.dirty_since.is_some(), "the note is marked for saving");
        assert!(
            image::open(root.join("assets/pasted file8.png")).is_ok(),
            "the asset is a readable picture"
        );

        // What the note now holds is a picture block the editor draws in place.
        let blocks = crate::ui_markdown::blocks(&doc.buf);
        assert_eq!(blocks.len(), 1);
        assert!(matches!(
            blocks[0].kind,
            crate::ui_markdown::BlockKind::Image(_)
        ));

        // Ordinary text is still ordinary text.
        assert!(!paste_text_into(
            &root,
            &mut doc.buf,
            &mut doc.line,
            &mut doc.column,
            &mut doc.error,
            "just words"
        ));

        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn inserting_into_an_empty_note_starts_at_the_top() {
        let mut buf = String::new();
        insert_at(&mut buf, 1, 1, "![](assets/a.png)");
        assert_eq!(buf, "![](assets/a.png)\n");
    }

    fn blank_doc(path: std::path::PathBuf) -> NoteDoc {
        NoteDoc {
            path,
            find: None,
            buf: String::new(),
            saved: String::new(),
            error: None,
            dirty_since: None,
            line: 1,
            column: 1,
            line2: 1,
            column2: 1,
            dropped: Vec::new(),
            refocus: false,
            open_link: None,
        }
    }

    #[test]
    fn a_note_title_is_the_file_name_alone() {
        let doc = blank_doc("notes/Meeting notes.md".into());
        assert_eq!(doc.title(), "Meeting notes");

        let doc = blank_doc("notes/.md".into());
        assert!(!doc.title().trim().is_empty(), "a title is never empty");
    }

    #[test]
    fn the_toolbar_wraps_a_selection_or_opens_markers_for_it() {
        let mut buf = "word".to_string();
        let (from, to) = apply_markup(&mut buf, 0, 4, Markup::Bold);
        assert_eq!(buf, "**word**");
        assert_eq!((from, to), (2, 6), "the word stays selected");

        let mut buf = "note".to_string();
        let (from, to) = apply_markup(&mut buf, 4, 4, Markup::Italic);
        assert_eq!(buf, "note**");
        assert_eq!((from, to), (5, 5), "the caret waits between the markers");
    }

    #[test]
    fn the_toolbar_turns_lines_into_a_list_and_back() {
        let mut buf = "one\ntwo".to_string();
        let (from, to) = apply_markup(&mut buf, 0, 7, Markup::Bullet);
        assert_eq!(buf, "- one\n- two");
        let caret = buf.chars().count();
        assert_eq!((from, to), (caret, caret), "the caret ends after the last line");

        // Clicking the same tool again takes the bullets away.
        let len = buf.chars().count();
        apply_markup(&mut buf, 0, len, Markup::Bullet);
        assert_eq!(buf, "one\ntwo");
    }

    #[test]
    fn a_heading_button_never_removes_the_heading() {
        let mut buf = "# Title\n".to_string();
        apply_markup(&mut buf, 3, 3, Markup::Heading);
        assert_eq!(buf, "# Title\n", "H on an H1 line leaves it alone");

        let mut buf = "## Title\n".to_string();
        apply_markup(&mut buf, 4, 4, Markup::Subheading);
        assert_eq!(buf, "## Title\n", "H2 on an H2 line leaves it alone");

        // A list still toggles, so a stray bullet can be taken away.
        let mut buf = "- item\n".to_string();
        apply_markup(&mut buf, 2, 2, Markup::Bullet);
        assert_eq!(buf, "item\n");
    }

    #[test]
    fn a_new_block_marker_replaces_the_old_one() {
        let mut buf = "- item".to_string();
        apply_markup(&mut buf, 0, 6, Markup::Heading);
        assert_eq!(buf, "# item");

        let mut buf = "## item".to_string();
        apply_markup(&mut buf, 0, 7, Markup::Numbered);
        assert_eq!(buf, "1. item");
    }

    #[test]
    fn the_toolbar_links_the_selection() {
        let mut buf = "docs".to_string();
        let (from, to) = apply_markup(&mut buf, 0, 4, Markup::Link);
        assert_eq!(buf, "[docs](url)");
        assert_eq!(&buf[from..to], "url", "the url is selected, ready to type over");

        let mut buf = String::new();
        let (from, to) = apply_markup(&mut buf, 0, 0, Markup::Link);
        assert_eq!(buf, "[text](url)");
        assert_eq!(&buf[from..to], "text");
    }

    #[test]
    fn the_toolbar_opens_a_fenced_block_on_its_own_line() {
        let mut buf = "text".to_string();
        let (from, to) = apply_markup(&mut buf, 2, 2, Markup::Fence);
        assert_eq!(buf, "```\n\n```\ntext");
        assert_eq!((from, to), (4, 4), "the caret sits inside the fence");

        let mut buf = "one\ntwo".to_string();
        let (from, _) = apply_markup(&mut buf, 5, 5, Markup::Fence);
        assert_eq!(buf, "one\n```\n\n```\ntwo");
        assert_eq!(from, 8, "the fence starts on its own line");
    }

    #[test]
    fn the_table_tool_writes_a_table_on_its_own_line() {
        let mut buf = "text".to_string();
        let (from, to) = apply_markup(&mut buf, 0, 4, Markup::Table);
        assert_eq!(
            buf,
            "| Column 1 | Column 2 |\n| -------- | -------- |\n|          |          |\ntext",
            "a two-column table, ready to type over"
        );
        assert_eq!(
            &buf[byte_of(&buf, from)..byte_of(&buf, to)],
            "Column 1",
            "the first heading is selected"
        );

        // A table started in the middle of a line still gets its own lines.
        let mut buf = "one\ntwo".to_string();
        apply_markup(&mut buf, 5, 5, Markup::Table);
        assert!(buf.starts_with("one\n| Column 1 |"), "the table starts a line");
    }

    /// Click a toolbar button by the position its label is painted at.
    fn click_tool(ctx: &egui::Context, vault: &Vault, doc: &mut NoteDoc, label: &str) {
        let output = ctx.run(frame(600.0, 500.0), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| body(ui, vault, doc, 0, false));
        });
        let mut at = None;
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                if text.galley.job.text == label && clipped.clip_rect.contains(text.pos) {
                    at = Some(text.pos + text.galley.size() * 0.5);
                }
            }
        }
        let at = at.unwrap_or_else(|| panic!("the {label} button is not drawn"));

        let mut moved = frame(600.0, 500.0);
        moved.events = vec![egui::Event::PointerMoved(at)];
        let _ = ctx.run(moved, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| body(ui, vault, doc, 0, false));
        });

        for pressed in [true, false] {
            let mut input = frame(600.0, 500.0);
            input.events = vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            }];
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| body(ui, vault, doc, 0, false));
            });
        }
    }

    fn frame(width: f32, height: f32) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            ..Default::default()
        }
    }

    #[test]
    fn pressing_h_writes_a_heading_into_the_file() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);

        let root = std::env::temp_dir().join(format!("delta-tool-h-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");

        let mut doc = blank_doc(root.join("notes/Heading.md"));
        doc.buf = "Title\n".to_string();
        doc.saved = doc.buf.clone();

        click_tool(&ctx, &vault, &mut doc, "H");
        assert_eq!(doc.buf, "# Title\n", "H makes the line a heading");
        assert!(doc.dirty_since.is_some(), "the heading is saved");

        std::fs::remove_dir_all(&root).ok();
    }

    /// Press one key on the note, the way a user types after a tool press.
    fn press_key(ctx: &egui::Context, vault: &Vault, doc: &mut NoteDoc, key: egui::Key) {
        let mut input = frame(600.0, 500.0);
        input.events = vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        }];
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| body(ui, vault, doc, 0, false));
        });
    }

    #[test]
    fn heading_levels_work_on_an_empty_line() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);

        let root = std::env::temp_dir().join(format!("delta-heading-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");

        let mut doc = blank_doc(root.join("notes/Empty.md"));

        click_tool(&ctx, &vault, &mut doc, "H");
        assert_eq!(doc.buf, "# ", "H opens a heading");
        click_tool(&ctx, &vault, &mut doc, "H2");
        assert_eq!(doc.buf, "## ", "H2 changes the level, it does not remove it");
        click_tool(&ctx, &vault, &mut doc, "H");
        assert_eq!(doc.buf, "# ", "H goes back up");
        click_tool(&ctx, &vault, &mut doc, "H");
        assert_eq!(doc.buf, "# ", "pressing H again keeps the heading");

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_heading_then_enter_then_h2_keeps_the_first_heading() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);

        let root = std::env::temp_dir().join(format!("delta-heading-enter-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");

        let mut doc = blank_doc(root.join("notes/Enter.md"));
        doc.buf = "Title\n".to_string();
        doc.saved = doc.buf.clone();

        click_tool(&ctx, &vault, &mut doc, "H");
        press_key(&ctx, &vault, &mut doc, egui::Key::Enter);
        click_tool(&ctx, &vault, &mut doc, "H2");

        assert_eq!(
            doc.buf, "# Title\n## \n",
            "Enter starts a new line under the heading instead of rewriting it"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn heading_tools_change_level_in_place() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);

        let root = std::env::temp_dir().join(format!("delta-heading-levels-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");

        let mut doc = blank_doc(root.join("notes/Levels.md"));
        doc.buf = "Title\n".to_string();
        doc.saved = doc.buf.clone();

        click_tool(&ctx, &vault, &mut doc, "H");
        assert_eq!(doc.buf, "# Title\n", "H makes a heading");
        click_tool(&ctx, &vault, &mut doc, "H2");
        assert_eq!(doc.buf, "## Title\n", "H2 takes the heading one level down");
        click_tool(&ctx, &vault, &mut doc, "H");
        assert_eq!(doc.buf, "# Title\n", "H goes back up instead of stacking");

        std::fs::remove_dir_all(&root).ok();
    }

    /// Put the caret in a table cell and press Tab, the way a user fills one
    /// in: the editor must move the caret and leave the text alone.
    #[test]
    fn tab_moves_the_caret_across_a_table() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);

        let root = std::env::temp_dir().join(format!("delta-table-tab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");

        let mut doc = blank_doc(root.join("notes/Grid.md"));
        doc.buf = "| a | b |\n| --- | --- |\n| 1 | 2 |\n".to_string();
        doc.saved = doc.buf.clone();

        // Draw once to learn the editor's id, then give it the keyboard.
        let mut editor = None;
        let _ = ctx.run(frame(600.0, 500.0), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                editor = Some(ui.id().with(("note-editor", doc.path.clone(), 0usize)));
                body(ui, &vault, &mut doc, 0, false);
            });
        });
        let editor = editor.expect("the editor was drawn");
        doc.refocus = true;
        let _ = ctx.run(frame(600.0, 500.0), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| body(ui, &vault, &mut doc, 0, false));
        });

        let cell = char_at(&doc.buf, 3, 3);
        place_selection(&ctx, editor, cell, cell);
        press_key(&ctx, &vault, &mut doc, egui::Key::Tab);

        // Tab writes nothing: the caret moves into the next cell and the text
        // stays exactly as it was typed.
        assert_eq!(doc.buf, "| a | b |\n| --- | --- |\n| 1 | 2 |\n", "Tab writes no text");

        let state = egui::widgets::text_edit::TextEditState::load(&ctx, editor)
            .expect("the editor keeps its cursor");
        let caret = state
            .cursor
            .char_range()
            .map(|range| range.primary.index)
            .unwrap_or(0);
        let chars: Vec<char> = doc.buf.chars().collect();
        assert_eq!(
            chars.get(caret.saturating_sub(1)),
            Some(&'2'),
            "the caret is at the end of `2`"
        );

        // It lines up when the caret leaves, the way Obsidian formats on exit.
        let end = doc.buf.chars().count();
        place_selection(&ctx, editor, end, end);
        press_key(&ctx, &vault, &mut doc, egui::Key::ArrowRight);
        assert_eq!(
            doc.buf,
            "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n",
            "leaving the table lines it up"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_caret_comes_back_after_a_toolbar_press() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);

        let root = std::env::temp_dir().join(format!("delta-refocus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");

        let mut doc = blank_doc(root.join("notes/Refocus.md"));
        doc.buf = "text\n".to_string();
        doc.saved = doc.buf.clone();
        // As if a toolbar button had just been pressed.
        doc.refocus = true;

        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 500.0),
        ));

        let mut focused = false;
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let id = ui.id().with(("note-editor", doc.path.clone(), 0usize));
                body(ui, &vault, &mut doc, 0, false);
                focused = ui.ctx().memory(|memory| memory.has_focus(id));
            });
        });

        assert!(!doc.refocus, "the request is used once");
        assert!(focused, "the note keeps the caret after a toolbar press");

        std::fs::remove_dir_all(&root).ok();
    }

    /// egui-winit swallows the Ctrl+V press when the clipboard holds only a
    /// picture; its release must still be seen as a paste request.
    #[test]
    fn ctrl_v_release_triggers_image_paste() {
        let command = egui::Modifiers {
            command: true,
            ..Default::default()
        };
        let key = |pressed: bool, modifiers: egui::Modifiers| egui::Event::Key {
            key: egui::Key::V,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let (text, ctrl_v) = paste_trigger(&[key(false, command)]);
        assert!(text.is_none() && ctrl_v, "a Ctrl+V release asks for a paste");
        let (_, plain) = paste_trigger(&[key(false, egui::Modifiers::NONE)]);
        assert!(!plain, "typing a plain v is not a paste");
        let (text, ctrl_v) = paste_trigger(&[egui::Event::Paste("/tmp/a.png".to_string())]);
        assert_eq!(text.as_deref(), Some("/tmp/a.png"));
        assert!(!ctrl_v);
        let (_, pressed) = paste_trigger(&[key(true, command)]);
        assert!(pressed, "a press that reaches the app still counts");
    }

    #[test]
    fn every_toolbar_label_is_in_the_bundled_fonts() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(400.0, 300.0),
        ));

        let mut missing = Vec::new();
        let _ = ctx.run(input, |ctx| {
            for markup in Markup::ALL {
                let label = markup.label();
                let has = ctx.fonts(|fonts| {
                    fonts.has_glyphs(&egui::FontId::monospace(10.0), label)
                });
                if !has {
                    missing.push(label);
                }
            }
        });
        assert!(missing.is_empty(), "no glyph for the {missing:?} toolbar buttons");
    }
}

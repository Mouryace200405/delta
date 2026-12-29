//! The kanban board: a journal day's todos as cards in the three standard
//! columns, dragged between them and edited in a detail panel.
//!
//! The board edits the open journal document, so it is the same store the day
//! page and the calendar read: changing a card changes that day's todo, and the
//! normal autosave writes it. A card keeps its column, due date and note as
//! indented lines under its todo in the journal markdown.

use crate::theme;
use crate::ui_docs::DocsState;
use crate::ui_journal::JournalDoc;
use crate::ui_kit;
use chrono::{Days, Local, NaiveDate, NaiveTime, Timelike};
use delta_core::{Priority, Status, Todo, Vault};
use egui::{Align, Color32, FontId, Layout, Sense, Stroke};

const CARD_HEIGHT: f32 = 56.0;
/// Taller cards on a phone, so the tap target fits a fingertip.
const COMPACT_CARD_HEIGHT: f32 = 68.0;
const CARD_GAP: f32 = 6.0;
const DETAIL_WIDTH: f32 = 296.0;
const CHECKBOX_RIGHT: f32 = 26.0;

pub struct KanbanState {
    /// The day whose todos the board shows.
    pub date: NaiveDate,
    /// The column a narrow screen is looking at; the phone shows one at a time.
    pub column: Status,
    /// The card whose detail panel is open, by index in the day's todos.
    pub selected: Option<usize>,
    /// The card being dragged across the board, if any.
    drag: Option<usize>,
    /// The composer above the board.
    new_todo: String,
    new_priority: Priority,
}

impl KanbanState {
    pub fn new(date: NaiveDate) -> Self {
        Self {
            date,
            column: Status::Todo,
            selected: None,
            drag: None,
            new_todo: String::new(),
            new_priority: Priority::default(),
        }
    }

    /// Open a card's detail panel.
    fn open(&mut self, index: usize) {
        self.selected = Some(index);
    }
}

pub fn show(ui: &mut egui::Ui, vault: &Vault, docs: &mut DocsState, state: &mut KanbanState) {
    if docs.journals.get(&state.date).is_none() {
        docs.open_journal(vault, state.date);
    }

    let Some(day) = docs.journals.get(&state.date) else {
        ui_kit::empty(ui, "this day could not be opened");
        return;
    };
    let date = day.day.date;
    let total = day
        .day
        .todos
        .iter()
        .filter(|todo| !todo.text.trim().is_empty())
        .count();
    let done = day
        .day
        .todos
        .iter()
        .filter(|todo| todo.done && !todo.text.trim().is_empty())
        .count();
    let open = total - done;
    let today = Local::now().date_naive();

    // The date and the counters take a second line on a phone instead of
    // running into the day controls.
    let narrow = ui.available_width() < 560.0;
    if narrow {
        // A phone: the title names the screen, and the day has its own row of
        // big buttons underneath, so nothing is a tiny tap target.
        ui.horizontal(|ui| {
            ui_kit::section(ui, "board");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if day_button(ui, "Today", "go to today").clicked() && date != today {
                    state.date = today;
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if day_button(ui, "<", "previous day").clicked() {
                if let Some(previous) = date.checked_sub_days(Days::new(1)) {
                    state.date = previous;
                }
            }
            ui.add(
                egui::Label::new(
                    egui::RichText::new(date.format("%a, %d %b %Y").to_string())
                        .size(12.0)
                        .color(theme::text()),
                )
                .truncate(),
            );
            if day_button(ui, ">", "next day").clicked() {
                if let Some(next) = date.checked_add_days(Days::new(1)) {
                    state.date = next;
                }
            }
        });
        ui_kit::meta(ui, format!("{open} open · {done} done"));
    } else {
        ui.horizontal(|ui| {
            ui_kit::section(ui, "kanban");
            ui_kit::meta(
                ui,
                format!(
                    "{} · {open} open · {done} done",
                    date.format("%A, %d %B %Y")
                ),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui_kit::text_button(ui, "today", date == today).clicked() {
                    state.date = today;
                }
                if ui_kit::text_button(ui, ">", false)
                    .on_hover_text("next day")
                    .clicked()
                {
                    if let Some(next) = date.checked_add_days(Days::new(1)) {
                        state.date = next;
                    }
                }
                if ui_kit::text_button(ui, "<", false)
                    .on_hover_text("previous day")
                    .clicked()
                {
                    if let Some(previous) = date.checked_sub_days(Days::new(1)) {
                        state.date = previous;
                    }
                }
            });
        });
    }

    // A day change reloads from the vault next frame.
    if state.date != date {
        docs.open_journal(vault, state.date);
        state.drag = None;
        state.selected = None;
        return;
    }

    ui.add_space(3.0);
    ui_kit::hairline(ui);
    ui.add_space(8.0);

    let Some(doc) = docs.journals.get_mut(&state.date) else {
        return;
    };

    if let Some(err) = &doc.error {
        let first = err.lines().next().unwrap_or(err).to_string();
        ui.add(egui::Label::new(
            egui::RichText::new(first).size(10.0).color(theme::danger()),
        ))
        .on_hover_text(err.clone());
        ui.add_space(4.0);
    }

    composer(ui, doc, state);
    ui.add_space(10.0);

    // A card index that no longer exists (deleted, day reloaded) closes the panel.
    if state.selected.is_some_and(|index| index >= doc.day.todos.len()) {
        state.selected = None;
    }

    // A narrow screen gets one column and a full-width card editor instead of
    // four columns plus a side panel.
    if ui.available_width() < 640.0 {
        if state.selected.is_some() {
            egui::ScrollArea::vertical()
                .id_salt("kanban-card-compact")
                .auto_shrink([false, false])
                .show(ui, |ui| details(ui, doc, state));
            return;
        }
        // One column, inside a scroll: a long list then scrolls instead of
        // running off the bottom of the screen.
        egui::ScrollArea::vertical()
            .id_salt("kanban-column-compact")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                column_tabs(ui, doc, state);
                ui.add_space(6.0);
                single_column(ui, doc, state);
            });
        return;
    }

    let height = (ui.available_height() - 4.0).max(220.0);
    let showing = state.selected.is_some();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let full = ui.available_width();
        let board_width = if showing {
            (full - DETAIL_WIDTH - 14.0).max(340.0)
        } else {
            full
        };
        ui.allocate_ui_with_layout(
            egui::vec2(board_width, height),
            Layout::top_down(Align::Min),
            |ui| {
                ui.set_width(board_width);
                board(ui, doc, state);
            },
        );
        if showing {
            ui.add_space(14.0);
            ui.allocate_ui_with_layout(
                egui::vec2(DETAIL_WIDTH, height),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(DETAIL_WIDTH);
                    egui::ScrollArea::vertical()
                        .id_salt("kanban-card")
                        .auto_shrink([false, false])
                        .show(ui, |ui| details(ui, doc, state));
                },
            );
        }
    });
}

/// A tall text button for a phone.
fn day_button(ui: &mut egui::Ui, label: &str, tip: &str) -> egui::Response {
    let text = egui::RichText::new(label).size(12.0).color(theme::text_dim());
    ui.add(
        egui::Button::new(text)
            .fill(theme::bg_control())
            .stroke(Stroke::NONE)
            .rounding(theme::radius_control())
            .min_size(egui::vec2(40.0, 36.0)),
    )
    .on_hover_text(tip)
}

/// The card composer, so a board can be filled without going to the day page.
fn composer(ui: &mut egui::Ui, doc: &mut JournalDoc, state: &mut KanbanState) {
    let narrow = ui.available_width() < 560.0;
    if narrow {
        // Phone: the field gets the full width, and its controls sit on the
        // row below with room for a fingertip.
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.new_todo)
                .hint_text("New card — Enter to save")
                .desired_width(f32::INFINITY),
        );
        let mut add = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let code = state.new_priority.code().to_uppercase();
            let color = theme::priority_color(state.new_priority);
            if ui_kit::tag(ui, &code, color).clicked() {
                state.new_priority = state.new_priority.next();
            }
            ui_kit::meta(ui, format!("priority: {}", state.new_priority.label().to_lowercase()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if day_button(ui, "Add card", "add it to To do").clicked() {
                    add = true;
                }
            });
        });
        if add && !state.new_todo.trim().is_empty() {
            let mut todo = Todo::new(state.new_todo.trim());
            todo.priority = state.new_priority;
            doc.day.todos.push(todo);
            doc.touch();
            state.new_todo.clear();
            // Show the column the new card landed in.
            state.column = Status::Todo;
            state.selected = None;
        }
        return;
    }
    ui.horizontal(|ui| {
        let code = state.new_priority.code().to_uppercase();
        let color = theme::priority_color(state.new_priority);
        if ui_kit::tag(ui, &code, color)
            .on_hover_text(format!(
                "priority: {} — click to change",
                state.new_priority.label().to_lowercase()
            ))
            .clicked()
        {
            state.new_priority = state.new_priority.next();
        }

        let width = (ui.available_width() - 110.0).max(140.0);
        let response = ui.add(
            egui::TextEdit::singleline(&mut state.new_todo)
                .hint_text("add a card to To do — Enter to save")
                .desired_width(width),
        );
        let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let plus = ui_kit::icon_button(ui, ui_kit::Icon::Plus, "add card");
        if (submitted || plus.clicked()) && !state.new_todo.trim().is_empty() {
            let mut todo = Todo::new(state.new_todo.trim());
            todo.priority = state.new_priority;
            doc.day.todos.push(todo);
            doc.touch();
            let index = doc.day.todos.len() - 1;
            state.open(index);
            state.new_todo.clear();
            if submitted {
                response.request_focus();
            }
        }
    });
}

/// One column of the board: the three standard kanban states.
fn column_label(status: Status) -> &'static str {
    status.label()
}

fn column_color(status: Status) -> Color32 {
    match status {
        Status::Todo => theme::text_faint(),
        Status::Doing => theme::accent(),
        Status::Review => theme::warn(),
        Status::Done => theme::ok(),
    }
}

fn holds(status: Status, todo: &Todo) -> bool {
    !todo.text.trim().is_empty() && todo.status == status
}

/// The four columns as a row of buttons, for a screen too narrow to lay them
/// out side by side.
fn column_tabs(ui: &mut egui::Ui, doc: &JournalDoc, state: &mut KanbanState) {
    let gap = 6.0;
    let width = ((ui.available_width() - gap * 3.0) / 4.0).max(54.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for status in Status::ALL {
            let count = doc
                .day
                .todos
                .iter()
                .filter(|todo| holds(status, todo))
                .count();
            let selected = state.column == status;
            // Two lines per tab: the short column name, then its count. The
            // full name ("In progress") is too wide for four tabs on a phone.
            let short = match status {
                Status::Todo => "To do",
                Status::Doing => "Doing",
                Status::Review => "Review",
                Status::Done => "Done",
            };
            let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 52.0), Sense::click());
            // Segmented tabs: neutral selected ink step, no outline.
            ui.painter().rect_filled(
                rect,
                theme::radius_control(),
                if selected {
                    theme::bg_selected()
                } else {
                    theme::bg_control()
                },
            );
            let name_color = if selected {
                theme::text()
            } else {
                theme::text_dim()
            };
            ui.painter().text(
                egui::pos2(rect.center().x, rect.top() + 17.0),
                egui::Align2::CENTER_CENTER,
                short,
                egui::FontId::proportional(11.0),
                name_color,
            );
            ui.painter().text(
                egui::pos2(rect.center().x, rect.top() + 36.0),
                egui::Align2::CENTER_CENTER,
                count.to_string(),
                egui::FontId::proportional(13.0),
                if selected {
                    column_color(status)
                } else {
                    theme::text_faint()
                },
            );
            if response.clicked() {
                state.column = status;
                state.selected = None;
            }
        }
    });
}

/// One full-width column: the phone's board.
fn single_column(ui: &mut egui::Ui, doc: &mut JournalDoc, state: &mut KanbanState) {
    let status = state.column;
    let width = ui.available_width();
    let count = doc
        .day
        .todos
        .iter()
        .filter(|todo| holds(status, todo))
        .count();
    let height = (54.0 + count as f32 * (COMPACT_CARD_HEIGHT + CARD_GAP) + 40.0).max(220.0);
    let hit = 40.0;

    let mut select = None;
    let mut toggle = None;

    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_width(width);
            let surface = ui.painter().add(egui::Shape::Noop);

            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot.center(), 3.0, column_color(status));
                ui_kit::section(ui, column_label(status));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui_kit::meta(ui, format!("{count} card(s)"));
                });
            });
            ui.add_space(6.0);

            let mut empty = true;
            for index in 0..doc.day.todos.len() {
                if !holds(status, &doc.day.todos[index]) {
                    continue;
                }
                empty = false;
                let (card, response) = ui.allocate_exact_size(
                    egui::vec2(width - 8.0, COMPACT_CARD_HEIGHT),
                    Sense::click(),
                );
                paint_card(
                    ui,
                    card,
                    &doc.day.todos[index],
                    state.selected == Some(index),
                    response.hovered(),
                );
                if response.clicked() {
                    let pos = response
                        .interact_pointer_pos()
                        .unwrap_or(card.center());
                    if pos.x < card.left() + hit {
                        toggle = Some(index);
                    } else {
                        select = Some(index);
                    }
                }
                ui.add_space(CARD_GAP);
            }
            if empty {
                ui.add_space(2.0);
                let hint = format!(
                    "no cards in {} — pick another tab above",
                    column_label(status)
                );
                ui_kit::empty(ui, &hint);
            }

            let rect = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(width, height));
            ui.painter().set(
                surface,
                egui::Shape::rect_filled(rect, egui::Rounding::ZERO, theme::bg_app()),
            );
        },
    );

    if let Some(index) = toggle {
        if let Some(todo) = doc.day.todos.get_mut(index) {
            let done = todo.done;
            todo.set_done(!done);
            doc.touch();
        }
    }
    if let Some(index) = select {
        state.open(index);
    }
}

fn board(ui: &mut egui::Ui, doc: &mut JournalDoc, state: &mut KanbanState) {
    let gap = 10.0;
    let width = ((ui.available_width() - gap * 3.0) / 4.0).max(150.0);
    let tallest = Status::ALL
        .iter()
        .map(|status| {
            doc.day
                .todos
                .iter()
                .filter(|todo| holds(*status, todo))
                .count()
        })
        .max()
        .unwrap_or(0);
    let height = (54.0 + tallest as f32 * (CARD_HEIGHT + CARD_GAP) + 40.0).max(240.0);

    let mut slots: Vec<(Status, egui::Rect)> = Vec::new();
    let mut start_drag = None;
    let mut select = None;
    let mut toggle = None;

    egui::ScrollArea::horizontal()
        .id_salt("kanban-board")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for status in Status::ALL {
                    let rect = ui
                        .allocate_ui_with_layout(
                            egui::vec2(width, height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(width);
                                // Reserved first, filled at the end, so the
                                // surface stays behind the header and cards.
                                let surface = ui.painter().add(egui::Shape::Noop);

                                ui.horizontal(|ui| {
                                    let (dot, _) = ui.allocate_exact_size(
                                        egui::vec2(7.0, 7.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().circle_filled(
                                        dot.center(),
                                        3.0,
                                        column_color(status),
                                    );
                                    ui_kit::section(ui, column_label(status));
                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            let count = doc
                                                .day
                                                .todos
                                                .iter()
                                                .filter(|todo| holds(status, todo))
                                                .count();
                                            ui_kit::meta(ui, count.to_string());
                                        },
                                    );
                                });
                                ui.add_space(6.0);

                                let mut empty = true;
                                for index in 0..doc.day.todos.len() {
                                    if !holds(status, &doc.day.todos[index]) {
                                        continue;
                                    }
                                    empty = false;
                                    let (card, response) = ui.allocate_exact_size(
                                        egui::vec2(width - 8.0, CARD_HEIGHT),
                                        Sense::click_and_drag(),
                                    );
                                    let picked = state.drag == Some(index);
                                    paint_card(
                                        ui,
                                        card,
                                        &doc.day.todos[index],
                                        state.selected == Some(index) || picked,
                                        response.hovered(),
                                    );

                                    if response.drag_started() {
                                        start_drag = Some(index);
                                    }
                                    if response.clicked() {
                                        let pos = response
                                            .interact_pointer_pos()
                                            .unwrap_or(card.center());
                                        if pos.x < card.left() + CHECKBOX_RIGHT {
                                            toggle = Some(index);
                                        } else {
                                            select = Some(index);
                                        }
                                    }
                                    response.on_hover_text(
                                        "click to edit · tick to finish · drag to move",
                                    );
                                    ui.add_space(CARD_GAP);
                                }
                                if empty {
                                    ui.add_space(2.0);
                                    ui_kit::empty(ui, "no cards");
                                }

                                let rect = egui::Rect::from_min_size(
                                    ui.min_rect().min,
                                    egui::vec2(width, height),
                                );
                                ui.painter().set(
                                    surface,
                                    egui::Shape::rect_filled(
                                        rect,
                                        egui::Rounding::ZERO,
                                        theme::bg_app(),
                                    ),
                                );
                                rect
                            },
                        )
                        .inner;
                    slots.push((status, rect));
                }
            });
        });

    if let Some(index) = start_drag {
        state.drag = Some(index);
    }
    if let Some(index) = toggle {
        if let Some(todo) = doc.day.todos.get_mut(index) {
            let done = todo.done;
            todo.set_done(!done);
            doc.touch();
        }
    }
    if let Some(index) = select {
        state.open(index);
    }

    let Some(index) = state.drag else {
        return;
    };
    let pointer = ui.ctx().pointer_interact_pos();

    if let Some(pos) = pointer {
        if let Some((_, rect)) = slots.iter().find(|(_, rect)| rect.contains(pos)) {
            ui.painter().rect_stroke(
                *rect,
                theme::radius_md(),
                Stroke::new(1.0, theme::accent()),
            );
        }
        if let Some(todo) = doc.day.todos.get(index) {
            let galley =
                ui.fonts(|fonts| fonts.layout_job(title_job(todo)));
            let at = egui::pos2(pos.x + 10.0, pos.y - 10.0);
            ui.painter().rect_filled(
                egui::Rect::from_min_size(at, galley.size() + egui::vec2(12.0, 6.0)),
                theme::radius_sm(),
                theme::bg_active(),
            );
            ui.painter()
                .galley(at + egui::vec2(6.0, 3.0), galley, theme::text());
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }

    if ui.ctx().input(|input| input.pointer.any_released()) {
        if let Some(pos) = pointer {
            if let Some((status, _)) = slots.iter().find(|(_, rect)| rect.contains(pos)) {
                let mut moved = false;
                if let Some(todo) = doc.day.todos.get_mut(index) {
                    if todo.status != *status {
                        todo.set_status(*status);
                        moved = true;
                    }
                }
                if moved {
                    doc.touch();
                }
            }
        }
        state.drag = None;
    }
}

/// A card: title, its time/due/priority line and the first line of its note.
fn paint_card(ui: &egui::Ui, rect: egui::Rect, todo: &Todo, selected: bool, hovered: bool) {
    // Flat card: one neutral fill step, no border. Selection adds the one
    // accent mark at the leading edge instead of recolouring the whole card.
    let fill = if selected {
        theme::bg_selected()
    } else if hovered {
        theme::bg_hover()
    } else {
        theme::bg_card()
    };
    ui.painter().rect_filled(rect, theme::radius_card(), fill);
    if selected {
        let mark = egui::Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height()));
        ui.painter().rect_filled(mark, theme::radius_chip(), theme::accent());
    }

    // The notch on the left is the card's checkbox.
    let notch = egui::pos2(rect.left() + 14.0, rect.top() + 16.0);
    if todo.done {
        ui.painter().circle_filled(notch, 5.0, theme::ok());
        let mark = Stroke::new(1.3, theme::bg_app());
        ui.painter().line_segment(
            [notch + egui::vec2(-2.6, 0.2), notch + egui::vec2(-0.6, 2.4)],
            mark,
        );
        ui.painter().line_segment(
            [notch + egui::vec2(-0.6, 2.4), notch + egui::vec2(3.0, -2.4)],
            mark,
        );
    } else {
        ui.painter()
            .circle_stroke(notch, 5.0, Stroke::new(1.0, theme::text_faint()));
    }

    let painter = ui.painter().with_clip_rect(egui::Rect::from_min_max(
        egui::pos2(rect.left() + 24.0, rect.top() + 2.0),
        egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0),
    ));
    let left = rect.left() + 26.0;

    let title = ui.fonts(|fonts| fonts.layout_job(title_job(todo)));
    painter.galley(egui::pos2(left, rect.top() + 6.0), title, theme::text());

    let meta = ui.fonts(|fonts| fonts.layout_job(meta_job(todo)));
    painter.galley(egui::pos2(left, rect.top() + 24.0), meta, theme::text_faint());

    if !todo.note.trim().is_empty() {
        let note = ui.fonts(|fonts| fonts.layout_job(note_job(todo)));
        painter.galley(egui::pos2(left, rect.top() + 39.0), note, theme::text_faint());
    }
}

fn title_job(todo: &Todo) -> egui::text::LayoutJob {
    let color = if todo.done {
        theme::text_faint()
    } else {
        theme::text()
    };
    let mut job = egui::text::LayoutJob::single_section(
        todo.text.clone(),
        egui::TextFormat {
            font_id: FontId::new(11.5, egui::FontFamily::Proportional),
            color,
            strikethrough: if todo.done {
                Stroke::new(1.0, color)
            } else {
                Stroke::NONE
            },
            ..Default::default()
        },
    );
    job.wrap.max_width = f32::INFINITY;
    job
}

/// `08:30 · due 24 Nov · P1`, each part in its own colour.
fn meta_job(todo: &Todo) -> egui::text::LayoutJob {
    let mut parts: Vec<(String, Color32)> = Vec::new();
    if let Some(time) = todo.time {
        parts.push((time.format("%H:%M").to_string(), theme::accent_soft()));
    }
    if let Some(due) = todo.due {
        parts.push((format!("due {}", due.format("%d %b")), theme::warn()));
    }
    parts.push((
        todo.priority.code().to_uppercase(),
        theme::priority_color(todo.priority),
    ));

    let font = FontId::new(9.5, egui::FontFamily::Monospace);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    for (index, (text, color)) in parts.iter().enumerate() {
        if index > 0 {
            job.append(
                " · ",
                0.0,
                egui::TextFormat {
                    font_id: font.clone(),
                    color: theme::text_faint(),
                    ..Default::default()
                },
            );
        }
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: font.clone(),
                color: *color,
                ..Default::default()
            },
        );
    }
    job
}

fn note_job(todo: &Todo) -> egui::text::LayoutJob {
    let text = todo.note.lines().next().unwrap_or("").trim().to_string();
    let mut job = egui::text::LayoutJob::single_section(
        text,
        egui::TextFormat {
            font_id: FontId::new(9.5, egui::FontFamily::Proportional),
            color: theme::text_faint(),
            ..Default::default()
        },
    );
    job.wrap.max_width = f32::INFINITY;
    job
}

/// The open card: every field is editable here.
fn details(ui: &mut egui::Ui, doc: &mut JournalDoc, state: &mut KanbanState) {
    let Some(index) = state.selected else {
        return;
    };
    if index >= doc.day.todos.len() {
        state.selected = None;
        return;
    }

    let mut touched = false;
    let mut close = false;
    let mut delete = false;
    let narrow = ui.available_width() < 640.0;

    if narrow {
        // Back to the board, in words and at fingertip size.
        if day_button(ui, "< Board", "back to the board").clicked() {
            close = true;
        }
        ui.add_space(4.0);
    }

    ui_kit::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui_kit::section(ui, "card");
            if !narrow {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui_kit::remove_button(ui, "close card").clicked() {
                        close = true;
                    }
                });
            }
        });

        let todo = &mut doc.day.todos[index];

        ui.add_space(6.0);
        if narrow {
            // One row of four equal buttons, so the card's column is obvious
            // and one tap to change.
            ui.horizontal(|ui| {
                let gap = 4.0;
                let width = ((ui.available_width() - gap * 3.0) / 4.0).max(50.0);
                ui.spacing_mut().item_spacing.x = gap;
                for status in Status::ALL {
                    let short = match status {
                        Status::Todo => "To do",
                        Status::Doing => "Doing",
                        Status::Review => "Review",
                        Status::Done => "Done",
                    };
                    let selected = todo.status == status;
                    let text = egui::RichText::new(short).size(11.5).color(if selected {
                        theme::text()
                    } else {
                        theme::text_dim()
                    });
                    // Segmented control: selected ink step, no outline.
                    let button = egui::Button::new(text)
                        .fill(if selected {
                            theme::bg_selected()
                        } else {
                            theme::bg_control()
                        })
                        .stroke(Stroke::NONE)
                        .rounding(theme::radius_control());
                    if ui.add_sized(egui::vec2(width, 40.0), button).clicked() {
                        todo.set_status(status);
                        touched = true;
                    }
                }
            });
        } else {
            ui.horizontal(|ui| {
                for status in Status::ALL {
                    if ui_kit::text_button(ui, status.label(), todo.status == status).clicked() {
                        todo.set_status(status);
                        touched = true;
                    }
                }
            });
        }

        ui.add_space(8.0);
        ui_kit::section(ui, "title");
        let title = ui.add(
            egui::TextEdit::singleline(&mut todo.text)
                .hint_text("what is this card?")
                .desired_width(f32::INFINITY),
        );
        if title.changed() {
            touched = true;
        }

        ui.add_space(6.0);
        ui_kit::section(ui, "note");
        let note = ui.add(
            egui::TextEdit::multiline(&mut todo.note)
                .hint_text("details, links, anything")
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        if note.changed() {
            touched = true;
        }

        ui.add_space(8.0);
        ui_kit::section(ui, "time");
        ui.horizontal(|ui| {
            match todo.time {
                Some(time) => {
                    let mut minutes = time.hour() * 60 + time.minute();
                    let response = crate::ui_pickers::time_picker(ui, &mut minutes);
                    if response.changed() {
                        todo.time = NaiveTime::from_hms_opt(minutes / 60, minutes % 60, 0);
                        touched = true;
                    }
                    if ui_kit::remove_button(ui, "no time").clicked() {
                        todo.time = None;
                        touched = true;
                    }
                }
                None => {
                    if ui_kit::text_button(ui, "add a time", false).clicked() {
                        todo.time = NaiveTime::from_hms_opt(9, 0, 0);
                        touched = true;
                    }
                }
            }
        });

        ui.add_space(8.0);
        ui_kit::section(ui, "due date");
        if crate::ui_pickers::date_picker(ui, &mut todo.due) {
            touched = true;
        }

        ui.add_space(8.0);
        ui_kit::section(ui, "priority");
        ui.horizontal(|ui| {
            let code = todo.priority.code().to_uppercase();
            if ui_kit::tag(ui, &code, theme::priority_color(todo.priority))
                .on_hover_text(format!(
                    "{} — click to change",
                    todo.priority.label().to_lowercase()
                ))
                .clicked()
            {
                todo.priority = todo.priority.next();
                touched = true;
            }
        });

        ui.add_space(12.0);
        ui_kit::hairline(ui);
        ui.add_space(6.0);
        if ui_kit::text_button(ui, "delete card", false).clicked() {
            delete = true;
        }
    });

    if close {
        state.selected = None;
    }
    if delete {
        doc.day.todos.remove(index);
        state.selected = None;
        touched = true;
    }
    if touched {
        doc.touch();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 6).unwrap()
    }

    fn setup(tag: &str) -> (Vault, DocsState, KanbanState) {
        let root = std::env::temp_dir().join(format!("delta-kanban-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");
        let mut docs = DocsState::new();
        docs.open_journal(&vault, date());
        (vault, docs, KanbanState::new(date()))
    }

    fn draw(
        ctx: &egui::Context,
        vault: &Vault,
        docs: &mut DocsState,
        state: &mut KanbanState,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1000.0, 800.0),
        ));
        input.events = events;
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, vault, docs, state);
            });
        })
    }

    fn texts(output: &egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    }

    fn text_pos(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
    }

    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    fn with_card(
        docs: &mut DocsState,
        text: &str,
        priority: Priority,
        status: Status,
    ) -> usize {
        let doc = docs.journals.get_mut(&date()).expect("journal doc");
        let mut todo = Todo::new(text).with_priority(priority);
        todo.set_status(status);
        doc.day.todos.push(todo);
        doc.touch();
        doc.day.todos.len() - 1
    }

    #[test]
    fn a_card_sits_in_the_column_of_its_status() {
        let mut todo = Todo::new("write").with_priority(Priority::P2);
        assert!(holds(Status::Todo, &todo));
        assert!(!holds(Status::Doing, &todo));
        assert!(!holds(Status::Done, &todo));

        todo.set_status(Status::Doing);
        assert!(holds(Status::Doing, &todo));
        assert!(!holds(Status::Todo, &todo));

        todo.set_done(true);
        assert!(holds(Status::Done, &todo));
        assert!(!holds(Status::Doing, &todo));
        assert_eq!(todo.priority, Priority::P2, "the priority is kept");
    }

    #[test]
    fn the_board_draws_every_column_and_card() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (vault, mut docs, mut state) = setup("draw");
        with_card(&mut docs, "Ship it", Priority::P1, Status::Todo);

        let output = draw(&ctx, &vault, &mut docs, &mut state, Vec::new());
        let texts = texts(&output);

        for header in ["TO DO", "IN PROGRESS", "REVIEW", "DONE"] {
            assert!(
                texts.iter().any(|text| text == header),
                "the {header} column is drawn: {texts:?}"
            );
        }
        assert!(
            texts.iter().any(|text| text.contains("Ship it")),
            "each todo is a card: {texts:?}"
        );
    }

    #[test]
    fn a_card_opens_with_all_of_its_fields() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (vault, mut docs, mut state) = setup("fields");
        let index = with_card(&mut docs, "Ship it", Priority::P1, Status::Doing);
        {
            let doc = docs.journals.get_mut(&date()).expect("journal doc");
            doc.day.todos[index].note = "Talk to finance first.".into();
            doc.day.todos[index].due = NaiveDate::from_ymd_opt(2026, 12, 8);
            state.open(index);
        }

        let output = draw(&ctx, &vault, &mut docs, &mut state, Vec::new());
        let texts = texts(&output);

        for label in ["CARD", "TITLE", "NOTE", "TIME", "DUE DATE", "PRIORITY"] {
            assert!(
                texts.iter().any(|text| text == label),
                "the {label} field is drawn: {texts:?}"
            );
        }
        assert!(
            texts.iter().any(|text| text == "Talk to finance first."),
            "the note is editable text: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "Tue 08 Dec 2026"),
            "the due date is a picker button: {texts:?}"
        );
    }

    #[test]
    fn dragging_a_card_to_done_finishes_it() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (vault, mut docs, mut state) = setup("drag");
        with_card(&mut docs, "Ship it", Priority::P1, Status::Todo);

        let output = draw(&ctx, &vault, &mut docs, &mut state, Vec::new());
        let card = text_pos(&output, "Ship it").expect("the card is drawn");
        let done = text_pos(&output, "DONE").expect("the done column is drawn");
        let target = done + egui::vec2(10.0, 70.0);

        draw(&ctx, &vault, &mut docs, &mut state, vec![egui::Event::PointerMoved(card)]);
        draw(&ctx, &vault, &mut docs, &mut state, vec![press(card, true)]);
        draw(
            &ctx,
            &vault,
            &mut docs,
            &mut state,
            vec![egui::Event::PointerMoved(card + egui::vec2(24.0, 4.0))],
        );
        draw(
            &ctx,
            &vault,
            &mut docs,
            &mut state,
            vec![egui::Event::PointerMoved(target)],
        );
        draw(&ctx, &vault, &mut docs, &mut state, vec![press(target, false)]);

        let doc = docs.journals.get(&date()).expect("journal doc");
        assert_eq!(doc.day.todos[0].status, Status::Done, "the card landed in Done");
        assert!(doc.day.todos[0].done, "finishing the card ticks it");
        assert_eq!(doc.day.todos[0].priority, Priority::P1, "its level is kept");
    }
}

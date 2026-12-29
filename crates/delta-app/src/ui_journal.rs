//! A journal day: morning steps, the day's todos and free writing.
//!
//! Every segment edits in place. Todos are created from a compact composer
//! (time + priority + text) and the same rows are what the calendar reads.

use crate::{theme, ui_editor, ui_kit};
use chrono::{NaiveDate, NaiveTime, Timelike};
use egui::{Align, Key, Layout, RichText, Rounding, Sense, Stroke};
use std::time::Instant;
use delta_core::{Journal, JournalSave, MorningItem, Priority, Todo, Vault};

pub enum JournalAction {
    None,
    OpenCalendar,
}

pub struct JournalDoc {
    pub day: Journal,
    pub new_statement: String,
    pub new_todo: String,
    pub new_todo_minutes: u32,
    pub new_todo_has_time: bool,
    pub new_todo_priority: Priority,
    pub error: Option<String>,
    pub dirty_since: Option<Instant>,
    pub line: usize,
    pub column: usize,
}

impl JournalDoc {
    pub fn load(vault: &Vault, date: NaiveDate) -> Self {
        let priority = vault.config().default_priority;
        match vault.read_journal(date) {
            Ok(day) => Self {
                day,
                new_statement: String::new(),
                new_todo: String::new(),
                new_todo_minutes: 9 * 60,
                new_todo_has_time: true,
                new_todo_priority: priority,
                error: None,
                dirty_since: None,
                line: 1,
                column: 1,
            },
            Err(err) => Self {
                day: Journal::new(date),
                new_statement: String::new(),
                new_todo: String::new(),
                new_todo_minutes: 9 * 60,
                new_todo_has_time: true,
                new_todo_priority: priority,
                error: Some(err.to_string()),
                dirty_since: None,
                line: 1,
                column: 1,
            },
        }
    }

    pub fn touch(&mut self) {
        if self.dirty_since.is_none() {
            self.dirty_since = Some(Instant::now());
        }
    }

    pub fn save(&mut self, vault: &Vault) -> Result<Option<JournalSave>, String> {
        if self.dirty_since.is_none() {
            return Ok(None);
        }
        self.dirty_since = None;

        let mut day = self.day.clone();
        day.prune_blank_todos();

        match vault.save_journal(&day) {
            Ok(outcome) => {
                self.day = day;
                self.error = None;
                Ok(Some(outcome))
            }
            Err(err) => {
                self.error = Some(err.to_string());
                Err(err.to_string())
            }
        }
    }
}

pub fn body(ui: &mut egui::Ui, vault: &Vault, doc: &mut JournalDoc, compact: bool) -> JournalAction {
    if compact {
        return phone_body(ui, vault, doc);
    }
    let mut action = JournalAction::None;
    let mut touched = false;
    let template = vault.config().morning.clone();
    let date = doc.day.date;

    let state = if doc.dirty_since.is_some() {
        "unsaved"
    } else if vault.has_journal(date) {
        "saved"
    } else {
        "blank day"
    };
    let open = doc.day.open_todo_count();

    if ui.available_width() < 460.0 {
        // Two short rows beat one row that runs off the screen.
        ui.horizontal(|ui| {
            ui_kit::title(ui, date.format("%A").to_string(), 14.0);
            ui_kit::meta(ui, date.format("%d %b %Y").to_string());
        });
        ui.horizontal(|ui| {
            ui_kit::meta(ui, state);
            if open > 0 {
                ui_kit::meta(ui, format!("{open} open"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui_kit::text_button(ui, "calendar", false).clicked() {
                    action = JournalAction::OpenCalendar;
                }
            });
        });
    } else {
        ui.horizontal(|ui| {
            ui_kit::title(ui, date.format("%A").to_string(), 14.0);
            ui_kit::meta(ui, date.format("%d %B %Y").to_string());
            ui_kit::meta(ui, state);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui_kit::text_button(ui, "calendar", false).clicked() {
                    action = JournalAction::OpenCalendar;
                }
                if open > 0 {
                    ui_kit::meta(ui, format!("{open} open"));
                }
            });
        });
    }

    ui.add_space(3.0);
    ui_kit::hairline(ui);

    if let Some(err) = &doc.error {
        // One readable line, the full details on hover, instead of a dump.
        let first = err.lines().next().unwrap_or(err).to_string();
        ui.add(
            egui::Label::new(RichText::new(first).size(10.0).color(theme::danger()))
                .sense(Sense::hover()),
        )
        .on_hover_text(err.clone());
    }

    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt(("journal-scroll", date))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            morning_card(ui, doc, &template, &mut touched);
            todo_card(ui, doc, &mut touched, &mut action);
            journal_card(ui, date, doc, &mut touched, vault);
            ui.add_space(10.0);
        });

    if touched {
        doc.touch();
    }

    action
}

/// The phone form of a journal day: big touch targets, one control per line,
/// and the free writing clearly last. Tapping a card field never reaches the
/// editor below it.
fn phone_body(ui: &mut egui::Ui, vault: &Vault, doc: &mut JournalDoc) -> JournalAction {
    let mut action = JournalAction::None;
    let mut touched = false;
    let template = vault.config().morning.clone();
    let date = doc.day.date;
    let state = if doc.dirty_since.is_some() {
        "unsaved"
    } else if vault.has_journal(date) {
        "saved"
    } else {
        "blank day"
    };
    let open = doc.day.open_todo_count();

    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(
                RichText::new(date.format("%A").to_string())
                    .size(16.0)
                    .color(theme::text()),
            )
            .truncate(),
        );
    });
    ui_kit::meta(ui, date.format("%d %b %Y").to_string());
    if open > 0 {
        ui_kit::meta(ui, format!("{open} open"));
    }
    ui_kit::meta(ui, state);
    ui.add_space(4.0);
    if touch_text(ui, "Open calendar", false).clicked() {
        action = JournalAction::OpenCalendar;
    }

    if let Some(err) = &doc.error {
        let first = err.lines().next().unwrap_or(err).to_string();
        ui.add(
            egui::Label::new(RichText::new(first).size(10.5).color(theme::danger()))
                .sense(Sense::hover()),
        )
        .on_hover_text(err.clone());
    }

    ui.add_space(4.0);
    ui_kit::hairline(ui);
    ui.add_space(6.0);

    egui::ScrollArea::vertical()
        .id_salt(("journal-phone-scroll", date))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            phone_morning(ui, doc, &template, &mut touched);
            phone_todos(ui, doc, &mut touched, &mut action);
            journal_card(ui, date, doc, &mut touched, vault);
            ui.add_space(12.0);
        });

    if touched {
        doc.touch();
    }
    action
}

/// A 38×38 icon button for a fingertip.
fn touch_icon(ui: &mut egui::Ui, icon: ui_kit::Icon, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(38.0, 38.0), Sense::click());
    if response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, theme::radius_sm(), theme::bg_active());
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_sm(), theme::bg_hover());
    }
    let glyph = egui::Rect::from_center_size(rect.center(), egui::vec2(19.0, 19.0));
    ui_kit::draw_icon(
        ui.painter(),
        glyph,
        icon,
        if response.hovered() {
            theme::text()
        } else {
            theme::text_dim()
        },
    );
    response.on_hover_text(tip)
}

fn touch_text(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let text = RichText::new(label).size(12.0).color(if selected {
        theme::text()
    } else {
        theme::text_dim()
    });
    ui.add(
        egui::Button::new(text)
            .fill(if selected {
                theme::bg_selected()
            } else {
                theme::bg_control()
            })
            .stroke(Stroke::NONE)
            .rounding(theme::radius_control())
            .min_size(egui::vec2(0.0, 38.0)),
    )
}

fn phone_morning(
    ui: &mut egui::Ui,
    doc: &mut JournalDoc,
    template: &[String],
    touched: &mut bool,
) {
    ui_kit::card(ui, |ui| {
        ui_kit::section(ui, "morning");
        ui_kit::meta(ui, "steps and statements for the start");
        ui.add_space(6.0);

        // Template steps that are not in the day yet: one tap adds them.
        let mut suggestion = None;
        for statement in template {
            if doc.day.has_morning(statement) {
                continue;
            }
            let label = ui.add(
                egui::Label::new(
                    RichText::new(format!("+ {statement}"))
                        .size(12.0)
                        .color(theme::text_dim()),
                )
                .sense(Sense::click()),
            );
            if label.clicked() {
                suggestion = Some(statement.clone());
            }
            ui.add_space(2.0);
        }
        if let Some(statement) = suggestion {
            doc.day
                .morning
                .push(MorningItem::new(statement, false));
            *touched = true;
        }
        if !doc.day.morning.is_empty() {
            ui.add_space(4.0);
            ui_kit::hairline(ui);
            ui.add_space(4.0);
        }

        let mut remove = None;
        for index in 0..doc.day.morning.len() {
            ui.horizontal(|ui| {
                let item = &mut doc.day.morning[index];
                let done = item.done;
                let icon = if done {
                    ui_kit::Icon::Check
                } else {
                    ui_kit::Icon::Circle
                };
                let tip = if done { "mark not done" } else { "mark done" };
                if touch_icon(ui, icon, tip).clicked() {
                    item.done = !done;
                    *touched = true;
                }
                let width = (ui.available_width() - 42.0).max(60.0);
                let edit = item_edit(ui, &mut item.text, width, done, "step or statement");
                if edit.changed() {
                    *touched = true;
                }
                if touch_icon(ui, ui_kit::Icon::Close, "remove step").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            doc.day.morning.remove(index);
            *touched = true;
        }

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 44.0).max(60.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut doc.new_statement)
                    .hint_text("New step or statement")
                    .desired_width(width),
            );
            let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let plus = touch_icon(ui, ui_kit::Icon::Plus, "add statement");
            if (submitted || plus.clicked()) && !doc.new_statement.trim().is_empty() {
                doc.day
                    .morning
                    .push(MorningItem::new(doc.new_statement.trim(), false));
                doc.new_statement.clear();
                *touched = true;
            }
        });
    });
    ui.add_space(6.0);
}

fn phone_todos(
    ui: &mut egui::Ui,
    doc: &mut JournalDoc,
    touched: &mut bool,
    action: &mut JournalAction,
) {
    let open = doc.day.open_todo_count();
    let done = doc
        .day
        .todos
        .iter()
        .filter(|todo| todo.done && !todo.text.trim().is_empty())
        .count();

    ui_kit::card(ui, |ui| {
        ui_kit::section(ui, "todos");
        ui_kit::meta(ui, format!("{open} open · {done} done"));
        ui.add_space(6.0);

        // ---- new todo: write it, then pick time and priority, then add ------ 
        ui.add(
            egui::TextEdit::singleline(&mut doc.new_todo)
                .hint_text("New todo")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
        let mut add = false;
        ui.horizontal(|ui| {
            if touch_icon(ui, ui_kit::Icon::Clock, "give this todo a time")
                .on_hover_text("toggle a time")
                .clicked()
            {
                doc.new_todo_has_time = !doc.new_todo_has_time;
            }
            if doc.new_todo_has_time {
                let _ = crate::ui_pickers::time_picker(ui, &mut doc.new_todo_minutes);
            }
            let code = doc.new_todo_priority.code().to_uppercase();
            let color = theme::priority_color(doc.new_todo_priority);
            if ui_kit::tag(ui, &code, color).clicked() {
                doc.new_todo_priority = doc.new_todo_priority.next();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if touch_text(ui, "Add todo", false).clicked() {
                    add = true;
                }
            });
        });
        if add && !doc.new_todo.trim().is_empty() {
            let mut todo = Todo::new(doc.new_todo.trim());
            todo.priority = doc.new_todo_priority;
            if doc.new_todo_has_time {
                let minutes = doc.new_todo_minutes.min(1439);
                todo.time = NaiveTime::from_hms_opt(minutes / 60, minutes % 60, 0);
            }
            doc.day.todos.push(todo);
            doc.new_todo.clear();
            *touched = true;
        }

        ui.add_space(6.0);
        if doc.day.todos.is_empty() {
            ui_kit::empty(ui, "no todos yet — add one above");
            return;
        }
        ui_kit::hairline(ui);

        let mut order = doc.day.todo_order();
        order.sort_by_key(|&index| doc.day.todos[index].done);
        let mut remove = None;
        for index in order {
            let todo = &mut doc.day.todos[index];
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let done = todo.done;
                let icon = if done {
                    ui_kit::Icon::Check
                } else {
                    ui_kit::Icon::Circle
                };
                let tip = if done { "mark not done" } else {
                    "mark done"
                };
                if touch_icon(ui, icon, tip).clicked() {
                    todo.set_done(!done);
                    *touched = true;
                }
                let width = (ui.available_width() - 42.0).max(60.0);
                let done = todo.done;
                let edit = item_edit(ui, &mut todo.text, width, done, "what needs doing?");
                if edit.changed() {
                    *touched = true;
                }
                if touch_icon(ui, ui_kit::Icon::Close, "remove todo").clicked() {
                    remove = Some(index);
                }
            });
            ui.horizontal(|ui| {
                match todo.time {
                    Some(time) => {
                        let mut minutes = time.hour() * 60 + time.minute();
                        let response = crate::ui_pickers::time_picker(ui, &mut minutes);
                        if response.changed() {
                            todo.time = NaiveTime::from_hms_opt(minutes / 60, minutes % 60, 0);
                            *touched = true;
                        }
                        if touch_icon(ui, ui_kit::Icon::Close, "no time").clicked() {
                            todo.time = None;
                            *touched = true;
                        }
                    }
                    None => {
                        if touch_icon(ui, ui_kit::Icon::Clock, "give this todo a time").clicked() {
                            todo.time = NaiveTime::from_hms_opt(9, 0, 0);
                            *touched = true;
                        }
                    }
                }
                let code = todo.priority.code().to_uppercase();
                let color = theme::priority_color(todo.priority);
                if ui_kit::tag(ui, &code, color).clicked() {
                    todo.priority = todo.priority.next();
                    *touched = true;
                }
            });
            ui.add_space(4.0);
            ui_kit::hairline(ui);
        }
        if let Some(index) = remove {
            doc.day.todos.remove(index);
            *touched = true;
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if touch_text(ui, "Calendar", false).clicked() {
                *action = JournalAction::OpenCalendar;
            }
            if done > 0 && touch_text(ui, "Clear done", false).clicked() {
                doc.day.todos.retain(|todo| !todo.done);
                *touched = true;
            }
        });
    });
    ui.add_space(6.0);
}

fn morning_card(ui: &mut egui::Ui, doc: &mut JournalDoc, template: &[String], touched: &mut bool) {
    card(ui, "morning", "steps and statements for the start", |ui| {
        let mut suggestion = None;
        for statement in template {
            if doc.day.has_morning(statement) {
                continue;
            }
            let mut add = false;
            ui.horizontal(|ui| {
                if ui_kit::icon_button(ui, ui_kit::Icon::Circle, "start this step").clicked() {
                    add = true;
                }
                let label = ui.add(
                    egui::Label::new(
                        RichText::new(statement)
                            .size(11.5)
                            .color(theme::text_faint()),
                    )
                    .sense(Sense::click()),
                );
                if label.clicked() {
                    add = true;
                }
            });
            if add {
                suggestion = Some(statement.clone());
            }
        }
        if let Some(statement) = suggestion {
            doc.day
                .morning
                .push(MorningItem::new(statement, false));
            *touched = true;
        }

        if !doc.day.morning.is_empty() {
            ui.add_space(4.0);
            ui_kit::hairline(ui);
            ui.add_space(4.0);
        }

        let mut remove = None;
        for index in 0..doc.day.morning.len() {
            let item = &mut doc.day.morning[index];
            let done = item.done;
            ui.horizontal(|ui| {
                let icon = if done {
                    ui_kit::Icon::Check
                } else {
                    ui_kit::Icon::Circle
                };
                let tip = if done { "mark not done" } else { "mark done" };
                if ui_kit::icon_button(ui, icon, tip).clicked() {
                    item.done = !item.done;
                    *touched = true;
                }

                let width = field_width(ui, 20.0);
                let edit = item_edit(ui, &mut item.text, width, done, "step or statement");
                if edit.changed() {
                    *touched = true;
                }

                if ui_kit::remove_button(ui, "remove step").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            doc.day.morning.remove(index);
            *touched = true;
        }

        if !doc.day.morning.is_empty() {
            ui.add_space(4.0);
        }

        ui.horizontal(|ui| {
            let width = field_width(ui, 18.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut doc.new_statement)
                    .hint_text("add a step or statement — Enter to save")
                    .desired_width(width)
                    .frame(false)
                    .margin(egui::Margin::ZERO),
            );
            let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let plus = ui_kit::icon_button(ui, ui_kit::Icon::Plus, "add statement");
            if (submitted || plus.clicked()) && !doc.new_statement.trim().is_empty() {
                doc.day
                    .morning
                    .push(MorningItem::new(doc.new_statement.trim(), false));
                doc.new_statement.clear();
                if submitted {
                    response.request_focus();
                }
                *touched = true;
            }
        });
    });
}

fn todo_card(
    ui: &mut egui::Ui,
    doc: &mut JournalDoc,
    touched: &mut bool,
    action: &mut JournalAction,
) {
    let open = doc.day.open_todo_count();
    let done = doc
        .day
        .todos
        .iter()
        .filter(|todo| todo.done && !todo.text.trim().is_empty())
        .count();
    let subtitle = format!("{open} open · {done} done · mirrored on the calendar");
    card(ui, "todos", &subtitle, |ui| {
        // ---- composer: time, priority and text on one line -----------------
        ui.horizontal(|ui| {
            let tint = if doc.new_todo_has_time {
                theme::accent()
            } else {
                theme::text_faint()
            };
            if ui_kit::icon_button_tinted(
                ui,
                ui_kit::Icon::Clock,
                "give this todo a time",
                tint,
                theme::text(),
            )
            .clicked()
            {
                doc.new_todo_has_time = !doc.new_todo_has_time;
            }

            if doc.new_todo_has_time {
                let _ = crate::ui_pickers::time_picker(ui, &mut doc.new_todo_minutes);
            }

            let code = doc.new_todo_priority.code().to_uppercase();
            let color = theme::priority_color(doc.new_todo_priority);
            if ui_kit::tag(ui, &code, color)
                .on_hover_text(format!(
                    "priority: {} — click to change",
                    doc.new_todo_priority.label().to_lowercase()
                ))
                .clicked()
            {
                doc.new_todo_priority = doc.new_todo_priority.next();
            }

            let width = field_width(ui, 18.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut doc.new_todo)
                    .hint_text("add a todo — Enter to save")
                    .desired_width(width)
                    .frame(false)
                    .margin(egui::Margin::ZERO),
            );
            let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let plus = ui_kit::icon_button(ui, ui_kit::Icon::Plus, "add todo");
            if (submitted || plus.clicked()) && !doc.new_todo.trim().is_empty() {
                let mut todo = Todo::new(doc.new_todo.trim());
                todo.priority = doc.new_todo_priority;
                if doc.new_todo_has_time {
                    let minutes = doc.new_todo_minutes.min(1439);
                    todo.time = NaiveTime::from_hms_opt(minutes / 60, minutes % 60, 0);
                }
                doc.day.todos.push(todo);
                doc.new_todo.clear();
                if submitted {
                    response.request_focus();
                }
                *touched = true;
            }
        });

        ui.add_space(4.0);

        if doc.day.todos.is_empty() {
            ui_kit::empty(ui, "no todos yet — plan the day above");
            return;
        }

        ui_kit::hairline(ui);
        ui.add_space(2.0);

        let mut order = doc.day.todo_order();
        // Finished work sinks to the bottom but stays visible, struck out.
        order.sort_by_key(|&index| doc.day.todos[index].done);
        let mut remove = None;

        for index in order {
            let todo = &mut doc.day.todos[index];
            ui.horizontal(|ui| {
                // The checkbox is the card's Done column: keep the two in step.
                let mut done = todo.done;
                if ui.checkbox(&mut done, "").changed() {
                    todo.set_done(done);
                    *touched = true;
                }

                match todo.time {
                    Some(time) => {
                        let mut minutes = time.hour() * 60 + time.minute();
                        let response = crate::ui_pickers::time_picker(ui, &mut minutes);
                        if response.changed() {
                            todo.time = NaiveTime::from_hms_opt(minutes / 60, minutes % 60, 0);
                            *touched = true;
                        }
                        response.context_menu(|ui| {
                            if ui.button("clear time").clicked() {
                                todo.time = None;
                                *touched = true;
                                ui.close_menu();
                            }
                        });
                    }
                    None => {
                        if ui_kit::icon_button(ui, ui_kit::Icon::Clock, "give this todo a time")
                            .clicked()
                        {
                            todo.time = NaiveTime::from_hms_opt(9, 0, 0);
                            *touched = true;
                        }
                    }
                }

                let code = todo.priority.code().to_uppercase();
                let color = theme::priority_color(todo.priority);
                if ui_kit::tag(ui, &code, color)
                    .on_hover_text("priority · click to change")
                    .clicked()
                {
                    todo.priority = todo.priority.next();
                    *touched = true;
                }

                let width = field_width(ui, 20.0);
                let done = todo.done;
                let edit = item_edit(ui, &mut todo.text, width, done, "what needs doing?");
                if edit.changed() {
                    *touched = true;
                }

                if ui_kit::remove_button(ui, "remove todo").clicked() {
                    remove = Some(index);
                }
            });
        }

        if let Some(index) = remove {
            doc.day.todos.remove(index);
            *touched = true;
        }

        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if ui_kit::text_button(ui, "calendar", false).clicked() {
                *action = JournalAction::OpenCalendar;
            }
            if done > 0 && ui_kit::text_button(ui, "clear done", false).clicked() {
                doc.day.todos.retain(|todo| !todo.done);
                *touched = true;
            }
        });
    });
}

fn journal_card(
    ui: &mut egui::Ui,
    date: NaiveDate,
    doc: &mut JournalDoc,
    touched: &mut bool,
    vault: &Vault,
) {
    let words = doc.day.body.split_whitespace().count();
    card(ui, "journal", "free writing · markdown", |ui| {
        // Scoped to this pane, so two panes on the same day stay separate.
        let id = ui.id().with(("journal-body", date));
        // On a narrow screen the caption is the first thing to go, so the word
        // count keeps its line to itself.
        let roomy = ui.available_width() > 420.0;
        ui.horizontal(|ui| {
            // A word count, not an editor readout: a line/column dump here reads
            // like debug output on a blank day.
            if doc.day.body.trim().is_empty() {
                ui_kit::meta(ui, "nothing written yet");
            } else {
                ui_kit::meta(ui, format!("{words} words"));
            }
            if roomy {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui_kit::meta(ui, "free writing, kept with the day");
                });
            }
        });
        ui.add_space(3.0);
        // Pasting a picture into the day works like it does in a note.
        if crate::ui_notes::paste_at(
            ui.ctx(),
            id,
            vault.root(),
            &mut doc.day.body,
            &mut doc.line,
            &mut doc.column,
            &mut doc.error,
        ) {
            *touched = true;
            crate::ui_notes::place_caret(ui.ctx(), id, &doc.day.body, doc.line, doc.column);
        }
        let result = ui_editor::markdown_editor(
            ui,
            id,
            &mut doc.day.body,
            10,
            doc.line,
            vault.root(),
            ui_editor::Find::default(),
        );
        doc.line = result.line;
        doc.column = result.column;
        if result.changed {
            *touched = true;
        }
    });
}

/// Inline single-line text that is struck through when its item is finished.
fn item_edit(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    done: bool,
    hint: &str,
) -> egui::Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = if done { theme::text_faint() } else { theme::text() };
    let strike = if done {
        Stroke::new(1.0, theme::text_faint())
    } else {
        Stroke::NONE
    };
    let mut layouter = move |ui: &egui::Ui, text: &str, _wrap: f32| {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_owned(),
            egui::TextFormat {
                font_id: font.clone(),
                color,
                strikethrough: strike,
                ..Default::default()
            },
        );
        // Single-line fields scroll instead of wrapping into a second row.
        job.wrap.max_width = f32::INFINITY;
        ui.fonts(|fonts| fonts.layout_job(job))
    };
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(width)
            .frame(false)
            .margin(egui::Margin::ZERO)
            .layouter(&mut layouter),
    )
}

/// Width left for an inline text field, keeping room for a trailing control.
///
/// The trailing control and one item gap are subtracted exactly, and the fields
/// are built with a zero margin, so a row can never grow past the card and push
/// its remove button off the edge.
fn field_width(ui: &egui::Ui, trailing: f32) -> f32 {
    let reserved = trailing + ui.spacing().item_spacing.x;
    (ui.available_width() - reserved).max(16.0)
}

fn card(ui: &mut egui::Ui, title: &str, subtitle: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui_kit::card(ui, |ui| {
        // One row height for every control keeps the trailing crosses in line.
        ui.spacing_mut().interact_size.y = 20.0;
        ui.horizontal(|ui| {
            ui_kit::section(ui, title);
            ui_kit::meta(ui, subtitle);
        });
        ui.add_space(4.0);
        body(ui);
    });
    ui.add_space(6.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect};

    fn setup(tag: &str) -> (Vault, JournalDoc) {
        let root = std::env::temp_dir().join(format!("delta-journal-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");
        let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let doc = JournalDoc::load(&vault, date);
        (vault, doc)
    }

    fn draw(
        ctx: &egui::Context,
        vault: &Vault,
        doc: &mut JournalDoc,
        width: f32,
    ) -> egui::FullOutput {
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 900.0)));
        ctx.run(input, |ctx| {
            egui::CentralPanel::default()
                .frame(
                    egui::Frame::none()
                        .fill(theme::bg_app())
                        .inner_margin(egui::Margin::symmetric(14.0, 12.0)),
                )
                .show(ctx, |ui| {
                    body(ui, vault, doc, false);
                });
        })
    }

    /// The right edge of the widest surface that is not the page background.
    fn widest_card(output: &egui::FullOutput) -> f32 {
        output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) if rect.rect.left() > 10.0 => Some(rect.rect.right()),
                _ => None,
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn rows_never_widen_a_card_past_the_page() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (vault, mut doc) = setup("fit");
        doc.day
            .morning
            .push(MorningItem::new("Water, no phone for 30 min", false));
        doc.day.todos.push(
            Todo::new("Draft the Q4 report and send it to finance before lunch")
                .with_time(NaiveTime::from_hms_opt(8, 30, 0).unwrap()),
        );
        doc.day.todos.push(Todo::new("Call the dentist"));

        for width in [1000.0, 820.0, 700.0, 560.0] {
            for _ in 0..3 {
                let output = draw(&ctx, &vault, &mut doc, width);
                let right = widest_card(&output);
                assert!(
                    right <= width - 14.0 + 1.0,
                    "at {width} a card reached {right}"
                );
            }
        }
    }

}


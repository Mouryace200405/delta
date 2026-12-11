//! Calendar: month, week and day views over the same two sources.
//!
//! Events reserve time and live in `calendar/events.json`; todos are read
//! straight out of the journal files, so the calendar never holds a second
//! copy of them. Month cells and the week/day time grids both show the two
//! kinds side by side, coloured differently.

use crate::app::Status;
use crate::{theme, ui_kit};
use chrono::{Datelike, Duration, Local, NaiveDate, NaiveTime, Timelike};
use egui::{Align, Align2, Color32, FontId, Layout, Rect, RichText, Rounding, Sense, Stroke, Vec2};
use std::collections::{BTreeMap, HashSet};
use delta_core::{Event, EventColor, EventStore, Vault};

#[derive(Clone)]
pub struct TodoChip {
    pub time: Option<NaiveTime>,
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CalendarView {
    Month,
    Week,
    Day,
}

impl CalendarView {
    pub fn label(self) -> &'static str {
        match self {
            CalendarView::Month => "Month",
            CalendarView::Week => "Week",
            CalendarView::Day => "Day",
        }
    }
}

pub struct EventDraft {
    pub id: Option<String>,
    pub title: String,
    pub date: NaiveDate,
    pub start_hour: i32,
    pub start_min: i32,
    pub end_hour: i32,
    pub end_min: i32,
    pub notes: String,
    pub color: EventColor,
}

impl EventDraft {
    pub fn new(date: NaiveDate) -> Self {
        Self {
            id: None,
            title: String::new(),
            date,
            start_hour: 9,
            start_min: 0,
            end_hour: 10,
            end_min: 0,
            notes: String::new(),
            color: EventColor::default(),
        }
    }

    pub fn from_event(event: &Event) -> Self {
        Self {
            id: Some(event.id.clone()),
            title: event.title.clone(),
            date: event.date,
            start_hour: event.start.hour() as i32,
            start_min: event.start.minute() as i32,
            end_hour: event.end.map(|t| t.hour() as i32).unwrap_or(10),
            end_min: event.end.map(|t| t.minute() as i32).unwrap_or(0),
            notes: event.notes.clone(),
            color: event.color,
        }
    }

    fn to_event(&self) -> Result<Event, String> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err("Give the event a title first.".to_string());
        }
        let start = NaiveTime::from_hms_opt(
            self.start_hour.clamp(0, 23) as u32,
            self.start_min.clamp(0, 59) as u32,
            0,
        )
        .ok_or_else(|| "Invalid start time".to_string())?;
        let end = NaiveTime::from_hms_opt(
            self.end_hour.clamp(0, 23) as u32,
            self.end_min.clamp(0, 59) as u32,
            0,
        )
        .ok_or_else(|| "Invalid end time".to_string())?;

        let mut event = Event::new(title, self.date, start, Some(end));
        event.notes = self.notes.trim().to_string();
        event.color = self.color;
        if let Some(id) = &self.id {
            event.id = id.clone();
        }
        Ok(event)
    }
}

pub struct CalendarState {
    pub view: CalendarView,
    pub month: NaiveDate,
    pub selected: NaiveDate,
    pub events: EventStore,
    pub conflicts: HashSet<String>,
    pub chips: BTreeMap<NaiveDate, Vec<TodoChip>>,
    chips_key: Option<(NaiveDate, i64)>,
    pub chips_dirty: bool,
    pub draft: Option<EventDraft>,
    pub error: Option<String>,
    scroll_to_hour: Option<i32>,
}

impl CalendarState {
    pub fn empty() -> Self {
        let today = Local::now().date_naive();
        Self {
            view: CalendarView::Month,
            month: first_of_month(today),
            selected: today,
            events: EventStore::default(),
            conflicts: HashSet::new(),
            chips: BTreeMap::new(),
            chips_key: None,
            chips_dirty: true,
            draft: None,
            error: None,
            scroll_to_hour: None,
        }
    }

    pub fn new(vault: &Vault, today: NaiveDate) -> Self {
        let mut state = Self::empty();
        state.selected = today;
        state.month = first_of_month(today);
        state.reload_events(vault);
        state.ensure_chips(vault);
        state
    }

    pub fn reload_events(&mut self, vault: &Vault) {
        match vault.load_events() {
            Ok(store) => {
                self.events = store;
                self.conflicts = self.events.conflicts();
                self.error = None;
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    /// The visible date range for the current view: (first day, day count).
    fn visible_range(&self) -> (NaiveDate, i64) {
        match self.view {
            CalendarView::Month => {
                let first = first_of_month(self.month);
                (
                    first - Duration::days(first.weekday().num_days_from_monday() as i64),
                    42,
                )
            }
            CalendarView::Week => (week_start(self.selected), 7),
            CalendarView::Day => (self.selected, 1),
        }
    }

    /// Journal todos are the single source for the calendar, so they are read
    /// from the journal files for whatever range the current view shows.
    pub fn ensure_chips(&mut self, vault: &Vault) {
        let (start, days) = self.visible_range();
        if !self.chips_dirty && self.chips_key == Some((start, days)) {
            return;
        }

        let mut chips: BTreeMap<NaiveDate, Vec<TodoChip>> = BTreeMap::new();
        for step in 0..days {
            let day = start + Duration::days(step);
            let Ok(journal) = vault.read_journal(day) else {
                continue;
            };
            let list: Vec<TodoChip> = journal
                .todos
                .iter()
                .filter(|todo| !todo.text.trim().is_empty())
                .map(|todo| TodoChip {
                    time: todo.time,
                    text: todo.text.clone(),
                    done: todo.done,
                })
                .collect();
            if !list.is_empty() {
                chips.insert(day, list);
            }
        }

        self.chips = chips;
        self.chips_key = Some((start, days));
        self.chips_dirty = false;
    }

    pub fn set_view(&mut self, view: CalendarView) {
        if self.view == view {
            return;
        }
        self.view = view;
        self.chips_dirty = true;
        if view != CalendarView::Month {
            self.scroll_to_hour = Some(default_scroll_hour());
        }
    }

    fn go_today(&mut self) {
        let today = Local::now().date_naive();
        self.selected = today;
        self.month = first_of_month(today);
        self.chips_dirty = true;
        if self.view != CalendarView::Month {
            self.scroll_to_hour = Some(default_scroll_hour());
        }
    }

    fn step(&mut self, direction: i32) {
        match self.view {
            CalendarView::Month => {
                let mut year = self.month.year();
                let mut month = self.month.month() as i32 + direction;
                while month < 1 {
                    month += 12;
                    year -= 1;
                }
                while month > 12 {
                    month -= 12;
                    year += 1;
                }
                if let Some(first) = NaiveDate::from_ymd_opt(year, month as u32, 1) {
                    self.month = first;
                    let day = self.selected.day().min(days_in_month(first));
                    self.selected =
                        NaiveDate::from_ymd_opt(year, month as u32, day).unwrap_or(first);
                }
            }
            CalendarView::Week => {
                self.selected += Duration::days(7 * direction as i64);
                self.month = first_of_month(self.selected);
            }
            CalendarView::Day => {
                self.selected += Duration::days(direction as i64);
                self.month = first_of_month(self.selected);
            }
        }
        self.chips_dirty = true;
    }

    fn title(&self) -> String {
        match self.view {
            CalendarView::Month => self.month.format("%B %Y").to_string(),
            CalendarView::Day => self.selected.format("%A, %d %B %Y").to_string(),
            CalendarView::Week => {
                let start = week_start(self.selected);
                let end = start + Duration::days(6);
                if start.month() == end.month() {
                    format!(
                        "{} – {} {}",
                        start.day(),
                        end.day(),
                        end.format("%B %Y")
                    )
                } else if start.year() == end.year() {
                    format!(
                        "{} {} – {} {}",
                        start.day(),
                        start.format("%b"),
                        end.day(),
                        end.format("%b %Y")
                    )
                } else {
                    format!(
                        "{} {} – {} {}",
                        start.day(),
                        start.format("%b %Y"),
                        end.day(),
                        end.format("%b %Y")
                    )
                }
            }
        }
    }

    /// Returns true when "+ Event" was pressed.
    fn toolbar(&mut self, ui: &mut egui::Ui) -> bool {
        let mut add = false;
        // On a phone the title takes its own line so the controls fit on one.
        let narrow = ui.available_width() < 620.0;
        if narrow {
            ui_kit::title(ui, self.title(), 14.0);
            ui.add_space(2.0);
        }
        ui.horizontal(|ui| {
            if !narrow {
                ui_kit::title(ui, self.title(), 15.0);
                ui.add_space(10.0);
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("Today").size(10.5))
                        .fill(theme::BG_CARD)
                        .stroke(Stroke::new(1.0, theme::LINE_SOFT))
                        .rounding(Rounding::ZERO),
                )
                .clicked()
            {
                self.go_today();
            }
            if ui.button("<").on_hover_text("Previous").clicked() {
                self.step(-1);
            }
            if ui.button(">").on_hover_text("Next").clicked() {
                self.step(1);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("+ Event").size(10.5))
                            .fill(theme::BG_CARD)
                            .stroke(Stroke::new(1.0, theme::LINE_SOFT))
                            .rounding(Rounding::ZERO),
                    )
                    .clicked()
                {
                    add = true;
                }
                ui.add_space(8.0);
                for view in [CalendarView::Day, CalendarView::Week, CalendarView::Month] {
                    let selected = self.view == view;
                    let response = ui_kit::text_button(ui, view.label(), selected);
                    if selected {
                        let rect = response.rect;
                        ui.painter().rect_filled(
                            Rect::from_min_max(
                                egui::pos2(rect.left(), rect.bottom() + 1.0),
                                egui::pos2(rect.right(), rect.bottom() + 2.0),
                            ),
                            Rounding::ZERO,
                            theme::ACCENT,
                        );
                    }
                    if response.clicked() {
                        self.set_view(view);
                    }
                }
            });
        });
        add
    }

    fn legend(&self, ui: &mut egui::Ui) {
        if ui.available_width() < 560.0 {
            ui_kit::meta(
                ui,
                if self.view == CalendarView::Month {
                    "tap a day · double-tap opens its journal"
                } else {
                    "tap a slot to add an event · double-tap opens the journal"
                },
            );
            return;
        }
        ui.horizontal(|ui| {
            ui_kit::meta(
                ui,
                "click a slot to add an event · double-click a day to open its journal",
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui_kit::meta(ui, "todo from the journal");
                let (rect, _) = ui.allocate_exact_size(Vec2::new(8.0, 8.0), Sense::hover());
                ui.painter().rect_filled(rect, Rounding::ZERO, theme::BG_INPUT);
                if let Some(err) = &self.error {
                    ui.label(RichText::new(err).size(10.0).color(theme::DANGER));
                }
            });
        });
    }

    /// Big month grid: hairline cells, today's number in an accent circle and
    /// two kinds of chips — events tinted, journal todos quiet.
    fn month_grid(&mut self, ui: &mut egui::Ui) -> Option<NaiveDate> {
        let mut open_journal = None;
        let col_w = ui.available_width() / 7.0;
        let today = Local::now().date_naive();

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for name in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] {
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(col_w, 18.0), Sense::hover());
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    name.to_uppercase(),
                    FontId::proportional(9.0),
                    theme::TEXT_FAINT,
                );
            }
        });
        ui.add_space(2.0);

        let available_height = ui.available_height().max(300.0);
        let cell_h = ((available_height - 4.0) / 6.0).max(56.0);

        let first = first_of_month(self.month);
        let grid_start = first - Duration::days(first.weekday().num_days_from_monday() as i64);

        for row in 0..6 {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for column in 0..7 {
                    let date = grid_start + Duration::days((row * 7 + column) as i64);
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(col_w, cell_h), Sense::click());
                    self.paint_month_cell(ui, rect, date, today);
                    if response.double_clicked() {
                        self.selected = date;
                        open_journal = Some(date);
                    } else if response.clicked() {
                        self.selected = date;
                    }
                }
            });
        }

        open_journal
    }

    fn paint_month_cell(&self, ui: &egui::Ui, rect: Rect, date: NaiveDate, today: NaiveDate) {
        let in_month = date.year() == self.month.year() && date.month() == self.month.month();
        let selected = date == self.selected;
        let weekend = matches!(date.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun);

        let fill = if selected {
            theme::BG_CARD
        } else if in_month {
            theme::BG_APP
        } else {
            theme::BG_PANEL
        };
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, Rounding::ZERO, fill);
        if weekend && !selected {
            painter.rect_filled(
                rect,
                Rounding::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 22),
            );
        }

        let line = Stroke::new(1.0, theme::LINE_SOFT);
        painter.line_segment([rect.left_top(), rect.right_top()], line);
        painter.line_segment([rect.left_top(), rect.left_bottom()], line);
        painter.line_segment(
            [egui::pos2(rect.right() - 1.0, rect.top()), rect.right_bottom() - Vec2::new(1.0, 0.0)],
            line,
        );

        let center = egui::pos2(rect.left() + 16.0, rect.top() + 15.0);
        let number_color = if date == today {
            painter.circle_filled(center, 9.5, theme::ACCENT);
            theme::BG_APP
        } else if selected {
            painter.circle_stroke(center, 9.5, Stroke::new(1.0, theme::ACCENT));
            theme::ACCENT
        } else if in_month {
            theme::TEXT
        } else {
            theme::TEXT_FAINT
        };
        painter.text(
            center,
            Align2::CENTER_CENTER,
            date.day().to_string(),
            FontId::proportional(10.5),
            number_color,
        );

        // ---- chips ---------------------------------------------------------
        let events = self.events.by_date(date);
        let todos = self.chips.get(&date);
        let total = events.len() + todos.map(|list| list.len()).unwrap_or(0);
        if total == 0 {
            return;
        }

        let inner_width = (rect.width() - 10.0).max(16.0);
        let max_chars = ((inner_width / 4.7) as usize).max(3);
        let row_h = 13.0;
        let gap = 1.5;
        let available = (rect.bottom() - (rect.top() + 27.0) - 2.0).max(0.0);
        let mut slots = (available / (row_h + gap)).floor() as usize;
        if total > slots {
            slots = slots.saturating_sub(1);
        }
        let mut y = rect.top() + 27.0;
        let mut drawn = 0usize;

        for event in events.iter() {
            if drawn >= slots {
                break;
            }
            let chip = Rect::from_min_size(
                egui::pos2(rect.left() + 5.0, y),
                Vec2::new(inner_width, row_h - 1.0),
            );
            painter.rect_filled(chip, Rounding::same(1.5), theme::event_tint(event.color));
            painter.rect_filled(
                Rect::from_min_size(chip.min, Vec2::new(2.0, chip.height())),
                Rounding::same(1.0),
                theme::event_color(event.color),
            );
            painter.text(
                egui::pos2(chip.left() + 6.0, chip.center().y),
                Align2::LEFT_CENTER,
                truncate(&event.title, max_chars),
                FontId::proportional(8.5),
                theme::TEXT,
            );
            y += row_h + gap;
            drawn += 1;
        }

        if let Some(list) = todos {
            for todo in list {
                if drawn >= slots {
                    break;
                }
                let chip = Rect::from_min_size(
                    egui::pos2(rect.left() + 5.0, y),
                    Vec2::new(inner_width, row_h - 1.0),
                );
                painter.rect_filled(chip, Rounding::same(1.5), theme::BG_PANEL);
                painter.circle_filled(
                    egui::pos2(chip.left() + 4.5, chip.center().y),
                    2.0,
                    if todo.done {
                        theme::TEXT_FAINT
                    } else {
                        theme::ACCENT
                    },
                );
                let prefix = todo
                    .time
                    .map(|time| format!("{} ", time.format("%H:%M")))
                    .unwrap_or_default();
                painter.text(
                    egui::pos2(chip.left() + 9.0, chip.center().y),
                    Align2::LEFT_CENTER,
                    truncate(&format!("{prefix}{}", todo.text), max_chars.saturating_sub(1)),
                    FontId::proportional(8.0),
                    if todo.done {
                        theme::TEXT_FAINT
                    } else {
                        theme::TEXT_DIM
                    },
                );
                y += row_h + gap;
                drawn += 1;
            }
        }

        if total > drawn {
            painter.text(
                egui::pos2(rect.left() + 7.0, y + 1.0),
                Align2::LEFT_TOP,
                format!("+{} more", total - drawn),
                FontId::proportional(8.0),
                theme::TEXT_FAINT,
            );
        }
    }

    /// Week and day share one time grid; `days` is 7 or 1.
    fn time_grid(&mut self, ui: &mut egui::Ui, start: NaiveDate, days: i64) -> Option<NaiveDate> {
        let mut open_journal = None;
        let today = Local::now().date_naive();
        let scroll_hour = self.scroll_to_hour.take();
        let width = (ui.available_width() - 2.0).max(220.0);
        let gutter = 40.0;
        // A week on a phone gets seven narrow but honest columns, never a grid
        // wider than the screen.
        let col_w = ((width - gutter) / days as f32).max(28.0);
        let header_h = 40.0;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_exact_size(Vec2::new(gutter, header_h), Sense::hover());
            for index in 0..days {
                let date = start + Duration::days(index);
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(col_w, header_h), Sense::click());
                let selected = date == self.selected;
                let painter = ui.painter();
                if selected {
                    painter.rect_filled(rect, Rounding::ZERO, theme::BG_PANEL);
                }
                painter.text(
                    egui::pos2(rect.center().x, rect.top() + 5.0),
                    Align2::CENTER_TOP,
                    date.format("%a").to_string().to_uppercase(),
                    FontId::proportional(9.0),
                    if selected {
                        theme::ACCENT
                    } else {
                        theme::TEXT_FAINT
                    },
                );
                let number_pos = egui::pos2(rect.center().x, rect.top() + 25.0);
                if date == today {
                    painter.circle_filled(number_pos, 10.0, theme::ACCENT);
                    painter.text(
                        number_pos,
                        Align2::CENTER_CENTER,
                        date.day().to_string(),
                        FontId::proportional(10.5),
                        theme::BG_APP,
                    );
                } else {
                    painter.text(
                        number_pos,
                        Align2::CENTER_CENTER,
                        date.day().to_string(),
                        FontId::proportional(12.0),
                        if selected {
                            theme::TEXT
                        } else {
                            theme::TEXT_DIM
                        },
                    );
                }
                if response.clicked() {
                    self.selected = date;
                }
                if response.double_clicked() {
                    self.selected = date;
                    open_journal = Some(date);
                }
            }
        });

        // ---- all-day strip: journal todos ----------------------------------
        let any_todos = (0..days)
            .any(|index| self.chips.contains_key(&(start + Duration::days(index))));
        if any_todos {
            let strip_h = 27.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(gutter, strip_h), Sense::hover());
                ui.painter().text(
                    rect.right_center() - Vec2::new(6.0, 0.0),
                    Align2::RIGHT_CENTER,
                    "all-day",
                    FontId::proportional(8.5),
                    theme::TEXT_FAINT,
                );
                for index in 0..days {
                    let date = start + Duration::days(index);
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(col_w, strip_h), Sense::hover());
                    let painter = ui.painter();
                    painter.line_segment(
                        [rect.left_top(), rect.left_bottom()],
                        Stroke::new(1.0, theme::LINE_SOFT),
                    );
                    let Some(list) = self.chips.get(&date) else {
                        continue;
                    };
                    let chip_w = (rect.width() - 6.0).max(20.0);
                    for (slot, chip) in list.iter().take(2).enumerate() {
                        let chip_rect = Rect::from_min_size(
                            egui::pos2(rect.left() + 3.0, rect.top() + 2.0 + slot as f32 * 11.5),
                            Vec2::new(chip_w, 10.5),
                        );
                        painter.rect_filled(chip_rect, Rounding::same(1.0), theme::BG_PANEL);
                        painter.circle_filled(
                            egui::pos2(chip_rect.left() + 4.5, chip_rect.center().y),
                            1.8,
                            if chip.done {
                                theme::TEXT_FAINT
                            } else {
                                theme::ACCENT
                            },
                        );
                        let prefix = chip
                            .time
                            .map(|time| format!("{} ", time.format("%H:%M")))
                            .unwrap_or_default();
                        painter
                            .with_clip_rect(chip_rect.shrink2(Vec2::new(2.0, 0.0)))
                            .text(
                                egui::pos2(chip_rect.left() + 8.0, chip_rect.center().y),
                                Align2::LEFT_CENTER,
                                format!("{prefix}{}", chip.text),
                                FontId::proportional(8.0),
                                if chip.done {
                                    theme::TEXT_FAINT
                                } else {
                                    theme::TEXT_DIM
                                },
                            );
                    }
                    if list.len() > 2 {
                        painter.text(
                            egui::pos2(rect.right() - 4.0, rect.bottom() - 3.0),
                            Align2::RIGHT_BOTTOM,
                            format!("+{}", list.len() - 2),
                            FontId::proportional(8.0),
                            theme::TEXT_FAINT,
                        );
                    }
                }
            });
            ui_kit::hairline(ui);
        }

        let mut clicked_slot: Option<(NaiveDate, u32)> = None;
        let mut clicked_event: Option<Event> = None;
        let hour_h = if days == 1 { 54.0 } else { 42.0 };
        let grid_height = 24.0 * hour_h;

        egui::ScrollArea::vertical()
            .id_salt(("calendar-time-grid", days))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(width, grid_height), Sense::hover());

                for hour in 0..=24 {
                    let y = rect.top() + hour as f32 * hour_h;
                    ui.painter().line_segment(
                        [egui::pos2(rect.left() + gutter, y), egui::pos2(rect.right(), y)],
                        Stroke::new(1.0, theme::LINE_SOFT),
                    );
                    if hour < 24 {
                        ui.painter().line_segment(
                            [
                                egui::pos2(rect.left() + gutter, y + hour_h * 0.5),
                                egui::pos2(rect.right(), y + hour_h * 0.5),
                            ],
                            Stroke::new(
                                1.0,
                                Color32::from_rgba_unmultiplied(0x2f, 0x34, 0x3d, 120),
                            ),
                        );
                        ui.painter().text(
                            egui::pos2(rect.left() + gutter - 7.0, y),
                            Align2::RIGHT_TOP,
                            format!("{hour:02}:00"),
                            FontId::monospace(8.5),
                            theme::TEXT_FAINT,
                        );
                    }
                }

                for index in 0..=days {
                    let x = rect.left() + gutter + index as f32 * col_w;
                    ui.painter().line_segment(
                        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                        Stroke::new(1.0, theme::LINE_SOFT),
                    );
                }

                for index in 0..days {
                    let date = start + Duration::days(index);
                    let col_left = rect.left() + gutter + index as f32 * col_w;

                    // Empty-slot click creates a one-hour draft.
                    let column_rect = Rect::from_min_size(
                        egui::pos2(col_left, rect.top()),
                        Vec2::new(col_w, grid_height),
                    );
                    let column = ui.interact(
                        column_rect,
                        egui::Id::new(("calendar-column", date)),
                        Sense::click(),
                    );
                    if column.clicked() {
                        if let Some(pointer) = column.interact_pointer_pos() {
                            let raw = ((pointer.y - rect.top()) / hour_h * 60.0).floor() as i64;
                            let snapped = (raw.clamp(0, 23 * 60) / 30 * 30) as u32;
                            clicked_slot = Some((date, snapped));
                        }
                    }

                    let events = self.events.by_date(date);
                    for (event, lane, lanes) in place_events(&events) {
                        let top = rect.top()
                            + event.start_minute() as f32 / 60.0 * hour_h
                            + 1.0;
                        let bottom = rect.top()
                            + event.end_minute().min(24 * 60) as f32 / 60.0 * hour_h
                            - 1.0;
                        let lane_w = (col_w - 3.0) / lanes as f32;
                        let block = Rect::from_min_max(
                            egui::pos2(col_left + 2.0 + lane as f32 * lane_w, top),
                            egui::pos2(
                                col_left + 2.0 + (lane as f32 + 1.0) * lane_w - 1.0,
                                bottom.max(top + 17.0),
                            ),
                        );
                        let response = ui.interact(
                            block,
                            egui::Id::new(("calendar-event", &event.id)),
                            Sense::click(),
                        );
                        if response.clicked() {
                            clicked_event = Some(event.clone());
                        }
                        if response.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let painter = ui.painter();
                        painter.rect_filled(block, Rounding::same(2.0), theme::event_tint(event.color));
                        painter.rect_filled(
                            Rect::from_min_size(block.min, Vec2::new(2.5, block.height())),
                            Rounding::same(1.0),
                            theme::event_color(event.color),
                        );
                        let max_chars = (((block.width() - 10.0) / 4.9) as usize).max(3);
                        painter.text(
                            block.min + Vec2::new(7.0, 3.0),
                            Align2::LEFT_TOP,
                            truncate(&event.title, max_chars),
                            FontId::proportional(9.5),
                            if self.conflicts.contains(&event.id) {
                                theme::DANGER
                            } else {
                                theme::TEXT
                            },
                        );
                        if block.height() > 27.0 {
                            let end = event
                                .end
                                .map(|time| time.format("%H:%M").to_string())
                                .unwrap_or_default();
                            painter.text(
                                block.min + Vec2::new(7.0, 15.0),
                                Align2::LEFT_TOP,
                                format!("{}–{}", event.start.format("%H:%M"), end),
                                FontId::proportional(8.0),
                                theme::TEXT_DIM,
                            );
                        }
                    }
                }

                // Current time marker, only on today's column.
                if today >= start && today < start + Duration::days(days) {
                    let index = (today - start).num_days() as f32;
                    let now = Local::now().time();
                    let minutes = now.hour() as f32 * 60.0 + now.minute() as f32;
                    let y = rect.top() + minutes / 60.0 * hour_h;
                    let x = rect.left() + gutter + index * col_w;
                    let stroke = Stroke::new(1.5, theme::DANGER);
                    ui.painter()
                        .line_segment([egui::pos2(x + 2.0, y), egui::pos2(x + col_w, y)], stroke);
                    ui.painter()
                        .circle_filled(egui::pos2(x + 2.0, y), 2.5, theme::DANGER);
                }

                if let Some(hour) = scroll_hour {
                    let y = rect.top() + hour as f32 * hour_h;
                    ui.scroll_to_rect(
                        Rect::from_min_size(egui::pos2(rect.left(), y), Vec2::new(1.0, 1.0)),
                        Some(Align::TOP),
                    );
                }
            });

        if let Some((date, minutes)) = clicked_slot {
            let end = (minutes + 60).min(23 * 60 + 30);
            let mut draft = EventDraft::new(date);
            draft.start_hour = (minutes / 60) as i32;
            draft.start_min = (minutes % 60) as i32;
            draft.end_hour = (end / 60) as i32;
            draft.end_min = (end % 60) as i32;
            self.selected = date;
            self.draft = Some(draft);
        }
        if let Some(event) = clicked_event {
            self.selected = event.date;
            self.draft = Some(EventDraft::from_event(&event));
        }

        open_journal
    }

    fn month_body(
        &mut self,
        ui: &mut egui::Ui,
        vault: &Vault,
        status: &mut Status,
    ) -> Option<NaiveDate> {
        let total_width = ui.available_width();
        let mut open_journal = None;

        // No room for a month and an agenda side by side: the grid takes the
        // width and the selected day's agenda drops underneath it.
        if total_width < 700.0 {
            let grid_height = (ui.available_height() - 150.0).clamp(260.0, 420.0);
            ui.allocate_ui_with_layout(
                Vec2::new(total_width, grid_height),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(total_width);
                    ui.set_height(grid_height);
                    open_journal = self.month_grid(ui);
                },
            );
            ui.add_space(8.0);
            ui_kit::hairline(ui);
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .id_salt("calendar-month-agenda")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(date) = self.day_panel(ui, vault, status) {
                        open_journal = Some(date);
                    }
                });
            return open_journal;
        }

        let total_height = ui.available_height().max(320.0);
        let right_width = 300.0_f32.min(total_width * 0.42);
        let left_width = (total_width - right_width - 12.0).max(320.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(left_width, total_height),
                Layout::top_down(Align::Min),
                |ui| {
                    open_journal = self.month_grid(ui);
                },
            );
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(
                Vec2::new(right_width, total_height),
                Layout::top_down(Align::Min),
                |ui| {
                    if let Some(date) = self.day_panel(ui, vault, status) {
                        open_journal = Some(date);
                    }
                },
            );
        });

        open_journal
    }

    fn day_panel(
        &mut self,
        ui: &mut egui::Ui,
        vault: &Vault,
        status: &mut Status,
    ) -> Option<NaiveDate> {
        let date = self.selected;
        let today = Local::now().date_naive();
        let mut open_journal = None;

        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(38.0, 38.0), Sense::hover());
            let painter = ui.painter();
            if date == today {
                painter.circle_filled(rect.center(), 17.0, theme::ACCENT);
            }
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                date.day().to_string(),
                theme::display(17.0),
                if date == today {
                    theme::BG_APP
                } else {
                    theme::TEXT
                },
            );
            ui.vertical(|ui| {
                ui_kit::title(ui, date.format("%A").to_string(), 13.0);
                ui_kit::meta(ui, date.format("%B %Y").to_string());
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("+ Event").size(10.5))
                            .fill(theme::BG_CARD)
                            .stroke(Stroke::new(1.0, theme::LINE_SOFT))
                            .rounding(Rounding::ZERO),
                    )
                    .clicked()
                {
                    self.draft = Some(EventDraft::new(date));
                }
            });
        });
        ui.add_space(8.0);

        let day_events: Vec<Event> = self.events.by_date(date).into_iter().cloned().collect();
        if day_events.is_empty() {
            ui.label(
                RichText::new("No events today.")
                    .size(10.5)
                    .color(theme::TEXT_FAINT),
            );
        }

        let mut edit: Option<String> = None;
        let mut remove: Option<String> = None;

        for event in &day_events {
            let clash = self.conflicts.contains(&event.id);
            ui_kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    let (bar, _) = ui.allocate_exact_size(Vec2::new(3.0, 30.0), Sense::hover());
                    ui.painter()
                        .rect_filled(bar, Rounding::ZERO, theme::event_color(event.color));
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&event.title)
                                .size(12.0)
                                .strong()
                                .color(if clash { theme::DANGER } else { theme::TEXT }),
                        );
                        ui.label(
                            RichText::new(event.duration_label())
                                .size(10.0)
                                .color(theme::TEXT_DIM),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui_kit::remove_button(ui, "delete event").clicked() {
                            remove = Some(event.id.clone());
                        }
                        if ui_kit::text_button(ui, "edit", false).clicked() {
                            edit = Some(event.id.clone());
                        }
                    });
                });
                if clash {
                    ui.label(
                        RichText::new("Clashes with another block on this day")
                            .size(9.5)
                            .color(theme::DANGER),
                    );
                }
                if !event.notes.trim().is_empty() {
                    ui.label(
                        RichText::new(&event.notes)
                            .size(10.0)
                            .color(theme::TEXT_FAINT),
                    );
                }
            });
            ui.add_space(4.0);
        }

        if let Some(id) = edit {
            if let Some(event) = self.events.get(&id).cloned() {
                self.draft = Some(EventDraft::from_event(&event));
            }
        }
        if let Some(id) = remove {
            if self.events.remove(&id) {
                match vault.save_events(&self.events) {
                    Ok(()) => {
                        self.conflicts = self.events.conflicts();
                        status.ok("Event deleted");
                    }
                    Err(err) => status.err(err.to_string()),
                }
            }
        }

        ui.add_space(10.0);
        ui_kit::hairline(ui);
        ui.add_space(8.0);

        ui.horizontal(|ui| {
            ui_kit::section(ui, "journal todos");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("open journal").clicked() {
                    open_journal = Some(date);
                }
            });
        });
        ui.add_space(4.0);

        let chips = self.chips.get(&date).cloned().unwrap_or_default();
        if chips.is_empty() {
            ui.label(
                RichText::new("Nothing written for this day. Blank days are never saved.")
                    .size(10.5)
                    .italics()
                    .color(theme::TEXT_FAINT),
            );
        } else {
            for chip in &chips {
                ui.horizontal(|ui| {
                    ui_kit::icon(
                        ui,
                        if chip.done {
                            ui_kit::Icon::Check
                        } else {
                            ui_kit::Icon::Circle
                        },
                        if chip.done {
                            theme::TEXT_FAINT
                        } else {
                            theme::ACCENT
                        },
                    );
                    if let Some(time) = chip.time {
                        ui.label(
                            RichText::new(time.format("%H:%M").to_string())
                                .size(10.0)
                                .monospace()
                                .color(theme::TEXT_DIM),
                        );
                    }
                    ui.label(RichText::new(&chip.text).size(11.5).color(if chip.done {
                        theme::TEXT_FAINT
                    } else {
                        theme::TEXT
                    }));
                });
            }
        }

        open_journal
    }

    fn event_window(&mut self, ctx: &egui::Context, vault: &Vault, status: &mut Status) {
        let Some(mut draft) = self.draft.take() else {
            return;
        };

        let mut window_open = true;
        let mut cancel = false;
        let mut save = false;
        let mut delete = false;
        let heading = if draft.id.is_some() {
            "Edit event"
        } else {
            "New event"
        };

        egui::Window::new(heading)
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.label(RichText::new("Title").size(10.0).color(theme::TEXT_FAINT));
                ui.add(
                    egui::TextEdit::singleline(&mut draft.title)
                        .hint_text("What is this time for?")
                        .desired_width(f32::INFINITY),
                );

                ui.add_space(6.0);
                ui.label(RichText::new("Date").size(10.0).color(theme::TEXT_FAINT));
                ui.horizontal(|ui| {
                    crate::ui_pickers::required_date_picker(ui, &mut draft.date);
                });

                ui.add_space(6.0);
                ui.label(
                    RichText::new("Reserved from / to")
                        .size(10.0)
                        .color(theme::TEXT_FAINT),
                );
                ui.horizontal(|ui| {
                    let mut start =
                        draft.start_hour.clamp(0, 23) as u32 * 60 + draft.start_min.clamp(0, 59) as u32;
                    if crate::ui_pickers::time_picker(ui, &mut start).changed() {
                        draft.start_hour = (start / 60) as i32;
                        draft.start_min = (start % 60) as i32;
                    }
                    ui.label(RichText::new("to").size(10.0).color(theme::TEXT_FAINT));
                    let mut end =
                        draft.end_hour.clamp(0, 23) as u32 * 60 + draft.end_min.clamp(0, 59) as u32;
                    if crate::ui_pickers::time_picker(ui, &mut end).changed() {
                        draft.end_hour = (end / 60) as i32;
                        draft.end_min = (end % 60) as i32;
                    }
                });

                ui.add_space(6.0);
                ui.label(RichText::new("Colour").size(10.0).color(theme::TEXT_FAINT));
                ui.horizontal(|ui| {
                    for color in EventColor::ALL {
                        let selected = draft.color == color;
                        let button = egui::Button::new(" ")
                            .fill(theme::event_color(color))
                            .stroke(if selected {
                                Stroke::new(2.0, theme::TEXT)
                            } else {
                                Stroke::NONE
                            })
                            .rounding(Rounding::same(1.0))
                            .min_size(Vec2::new(24.0, 16.0));
                        if ui.add(button).on_hover_text(color.label()).clicked() {
                            draft.color = color;
                        }
                    }
                });

                ui.add_space(6.0);
                ui.label(RichText::new("Notes").size(10.0).color(theme::TEXT_FAINT));
                ui.add(
                    egui::TextEdit::multiline(&mut draft.notes)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("Optional"),
                );

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(if draft.id.is_some() {
                            "Save changes"
                        } else {
                            "Create event"
                        })
                        .clicked()
                    {
                        save = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if draft.id.is_some() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Delete").clicked() {
                                delete = true;
                            }
                        });
                    }
                });
            });

        if delete {
            if let Some(id) = &draft.id {
                if self.events.remove(id) {
                    match vault.save_events(&self.events) {
                        Ok(()) => {
                            self.conflicts = self.events.conflicts();
                            self.chips_dirty = true;
                            status.ok("Event deleted");
                        }
                        Err(err) => status.err(err.to_string()),
                    }
                }
            }
            self.draft = None;
            return;
        }

        if save {
            match draft.to_event() {
                Ok(event) => {
                    if draft.id.is_some() {
                        self.events.update(event);
                    } else {
                        self.events.add(event);
                    }
                    match vault.save_events(&self.events) {
                        Ok(()) => {
                            self.conflicts = self.events.conflicts();
                            self.chips_dirty = true;
                            status.ok("Event saved");
                            self.draft = None;
                            return;
                        }
                        Err(err) => status.err(err.to_string()),
                    }
                }
                Err(message) => status.warn(message),
            }
        }

        if window_open && !cancel {
            self.draft = Some(draft);
        } else {
            self.draft = None;
        }
    }
}

pub fn show(
    ui: &mut egui::Ui,
    vault: &Vault,
    state: &mut CalendarState,
    status: &mut Status,
) -> Option<NaiveDate> {
    state.ensure_chips(vault);

    ui.add_space(1.0);
    if state.toolbar(ui) {
        let date = state.selected;
        state.draft = Some(EventDraft::new(date));
    }
    ui.add_space(4.0);
    state.legend(ui);
    ui.add_space(8.0);

    let open_journal = match state.view {
        CalendarView::Month => state.month_body(ui, vault, status),
        CalendarView::Week => {
            let start = week_start(state.selected);
            state.time_grid(ui, start, 7)
        }
        CalendarView::Day if ui.available_width() < 700.0 => {
            // No room for the hours and the day's list side by side: stack them.
            let date = state.selected;
            let mut open = None;
            egui::ScrollArea::vertical()
                .id_salt("calendar-day-compact")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    open = state.time_grid(ui, date, 1);
                    ui.add_space(10.0);
                    if let Some(day) = state.day_panel(ui, vault, status) {
                        open = Some(day);
                    }
                });
            open
        }
        CalendarView::Day => {
            let total_width = ui.available_width();
            let total_height = ui.available_height().max(320.0);
            let right_width = 300.0_f32.min(total_width * 0.42);
            let left_width = (total_width - right_width - 12.0).max(320.0);
            let mut open = None;
            ui.horizontal_top(|ui| {
                let date = state.selected;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_width, total_height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        open = state.time_grid(ui, date, 1);
                    },
                );
                ui.add_space(8.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(right_width, total_height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        if let Some(date) = state.day_panel(ui, vault, status) {
                            open = Some(date);
                        }
                    },
                );
            });
            open
        }
    };

    state.event_window(ui.ctx(), vault, status);
    open_journal
}

pub fn sidebar(ui: &mut egui::Ui, state: &mut CalendarState) {
    let today = Local::now().date_naive();
    ui.horizontal(|ui| {
        ui_kit::section(ui, "calendar");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("Today").clicked() {
                state.go_today();
            }
        });
    });

    ui.add_space(8.0);
    ui_kit::section(ui, "upcoming");
    ui.add_space(4.0);

    let mut upcoming: Vec<Event> = state
        .events
        .events
        .iter()
        .filter(|event| event.date >= today)
        .cloned()
        .collect();
    upcoming.sort_by_key(|event| (event.date, event.start));

    let conflicts = state.conflicts.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if upcoming.is_empty() {
                ui.label(
                    RichText::new("Nothing booked. Add events from any day.")
                        .size(10.5)
                        .italics()
                        .color(theme::TEXT_FAINT),
                );
                return;
            }

            let mut current: Option<NaiveDate> = None;
            for event in upcoming.iter().take(16) {
                if current != Some(event.date) {
                    if current.is_some() {
                        ui.add_space(5.0);
                    }
                    let day_label = if event.date == today {
                        format!("today · {}", event.date.format("%a %d %b"))
                    } else if event.date == today + Duration::days(1) {
                        format!("tomorrow · {}", event.date.format("%a %d %b"))
                    } else {
                        event.date.format("%a %d %b").to_string()
                    };
                    ui.label(
                        RichText::new(day_label.to_uppercase())
                            .size(8.5)
                            .family(theme::display_family())
                            .color(theme::TEXT_FAINT),
                    );
                    current = Some(event.date);
                }

                let clash = conflicts.contains(&event.id);
                ui.horizontal(|ui| {
                    let (bar, _) = ui.allocate_exact_size(Vec2::new(3.0, 26.0), Sense::hover());
                    ui.painter()
                        .rect_filled(bar, Rounding::ZERO, theme::event_color(event.color));
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&event.title)
                                .size(11.5)
                                .color(if clash { theme::DANGER } else { theme::TEXT }),
                        );
                        ui.label(
                            RichText::new(event.duration_label())
                                .size(9.0)
                                .color(theme::TEXT_FAINT),
                        );
                    });
                });
            }
        });
}

/// Monday of the week containing `date`.
fn week_start(date: NaiveDate) -> NaiveDate {
    date - Duration::days(date.weekday().num_days_from_monday() as i64)
}

fn first_of_month(date: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(date.year(), date.month(), 1).unwrap_or(date)
}

fn days_in_month(first: NaiveDate) -> u32 {
    let next = if first.month() == 12 {
        NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
    };
    next.map(|next| (next - first).num_days() as u32)
        .unwrap_or(28)
}

fn default_scroll_hour() -> i32 {
    (Local::now().hour() as i32 - 1).clamp(0, 21)
}

/// Spread overlapping events across side-by-side lanes; non-overlapping events
/// keep the full column width.
fn place_events<'a>(events: &[&'a Event]) -> Vec<(&'a Event, usize, usize)> {
    let mut sorted: Vec<&Event> = events.to_vec();
    sorted.sort_by_key(|event| (event.start_minute(), event.end_minute()));

    let mut lane_ends: Vec<u32> = Vec::new();
    let mut lanes: Vec<usize> = Vec::with_capacity(sorted.len());
    for event in &sorted {
        let start = event.start_minute();
        let lane = match lane_ends.iter().position(|end| *end <= start) {
            Some(lane) => lane,
            None => {
                lane_ends.push(0);
                lane_ends.len() - 1
            }
        };
        lane_ends[lane] = event.end_minute();
        lanes.push(lane);
    }

    let mut out = Vec::with_capacity(sorted.len());
    let mut i = 0usize;
    while i < sorted.len() {
        let mut j = i + 1;
        let mut cluster_end = sorted[i].end_minute();
        let mut max_lane = lanes[i];
        while j < sorted.len() && sorted[j].start_minute() < cluster_end {
            cluster_end = cluster_end.max(sorted[j].end_minute());
            max_lane = max_lane.max(lanes[j]);
            j += 1;
        }
        let count = max_lane + 1;
        for k in i..j {
            out.push((sorted[k], lanes[k], count));
        }
        i = j;
    }
    out
}

fn truncate(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let cut: String = trimmed
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    format!("{cut}…")
}

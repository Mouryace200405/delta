//! In-app pickers: a 24-hour clock and a one-month calendar, so times and dates
//! are picked instead of typed.
//!
//! Both are compact buttons that open a popup below themselves. The clock still
//! answers the mouse wheel by five minutes while the pointer is over it.

use crate::theme;
use crate::ui_kit;
use chrono::{Datelike, Local, Months, NaiveDate, Timelike};
use egui::{Align, Button, Layout, RichText, Stroke};

const POPUP_WIDTH: f32 = 214.0;
const CELL_WIDTH: f32 = 26.0;

/// A `HH:MM` button with a 24-hour picker. The response is `changed` whenever
/// the time moved, from the grid, the wheel or "now".
pub fn time_picker(ui: &mut egui::Ui, minutes: &mut u32) -> egui::Response {
    let mut changed = false;
    let mut close = false;
    let label = format!("{:02}:{:02}", *minutes / 60, *minutes % 60);
    let mut response = ui.add(
        Button::new(RichText::new(label).size(11.0).monospace())
            .fill(theme::bg_control())
            .stroke(Stroke::NONE)
            .rounding(theme::radius_control())
            .min_size(egui::vec2(58.0, 20.0)),
    );
    let popup_id = ui.make_persistent_id(("clock-picker", response.id));

    // The wheel nudges the time while the pointer is over the clock.
    if response.hovered() {
        let scroll = ui.ctx().input(|input| input.smooth_scroll_delta.y);
        if scroll.abs() > 0.5 {
            ui.ctx()
                .input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
            let next = stepped(*minutes, scroll);
            if next != *minutes {
                *minutes = next;
                changed = true;
            }
        }
    }
    if response.clicked() {
        ui.memory_mut(|memory| memory.toggle_popup(popup_id));
    }

    egui::popup_below_widget(
        ui,
        popup_id,
        &response,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.set_width(POPUP_WIDTH - 8.0);
            ui.horizontal(|ui| {
                ui_kit::section(ui, "24-hour clock");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui_kit::meta(ui, format!("{:02}:{:02}", *minutes / 60, *minutes % 60));
                });
            });
            ui.add_space(2.0);

            let hour = *minutes / 60;
            for row in 0..4 {
                ui.horizontal(|ui| {
                    for column in 0..6 {
                        let value = row * 6 + column;
                        if cell(ui, &format!("{value:02}"), value == hour, false, CELL_WIDTH)
                            .clicked()
                        {
                            *minutes = value * 60 + *minutes % 60;
                            changed = true;
                        }
                    }
                });
            }

            ui.add_space(4.0);
            ui_kit::hairline(ui);
            ui.add_space(4.0);

            let minute = *minutes % 60;
            for row in 0..2 {
                ui.horizontal(|ui| {
                    for column in 0..6 {
                        let value = (row * 6 + column) * 5;
                        let selected = minute / 5 * 5 == value;
                        if cell(ui, &format!("{value:02}"), selected, false, CELL_WIDTH).clicked() {
                            *minutes = *minutes / 60 * 60 + value;
                            changed = true;
                            close = true;
                        }
                    }
                });
            }

            ui.add_space(4.0);
            if ui_kit::text_button(ui, "now", false).clicked() {
                let now = Local::now().time();
                *minutes = now.hour() * 60 + now.minute();
                changed = true;
                close = true;
            }
        },
    );

    if close {
        ui.memory_mut(|memory| memory.close_popup());
    }
    if changed {
        response.mark_changed();
    }
    response.on_hover_text("click to pick a time · scroll to nudge")
}

/// One wheel notch moves the time by five minutes, clamped to the day.
fn stepped(minutes: u32, scroll: f32) -> u32 {
    let step: i64 = if scroll > 0.0 { 5 } else { -5 };
    (minutes as i64 + step).clamp(0, 1439) as u32
}

/// A date button with a one-month calendar. Returns true when the date changed.
///
/// `None` means "no date": the picker then starts on the current month.
pub fn date_picker(ui: &mut egui::Ui, date: &mut Option<NaiveDate>) -> bool {
    month_picker(ui, date, true)
}

/// The same calendar for a date that must exist (a calendar event, say).
pub fn required_date_picker(ui: &mut egui::Ui, date: &mut NaiveDate) -> bool {
    let mut picked = Some(*date);
    let changed = month_picker(ui, &mut picked, false);
    if let Some(day) = picked {
        *date = day;
    }
    changed
}

fn month_picker(ui: &mut egui::Ui, date: &mut Option<NaiveDate>, allow_clear: bool) -> bool {
    let mut changed = false;
    let mut close = false;
    let today = Local::now().date_naive();

    let label = match *date {
        Some(day) => day.format("%a %d %b %Y").to_string(),
        None => "pick a date".to_string(),
    };
    let response = ui.add(
        Button::new(
            RichText::new(label)
                .size(11.0)
                .color(if date.is_some() {
                    theme::text()
                } else {
                    theme::text_faint()
                }),
        )
        .fill(theme::bg_control())
        .stroke(Stroke::NONE)
        .rounding(theme::radius_control())
        .min_size(egui::vec2(128.0, 20.0)),
    );
    let popup_id = ui.make_persistent_id(("calendar-picker", response.id));
    let month_id = popup_id.with("month");

    if response.clicked() {
        let opening = !ui.memory(|memory| memory.is_popup_open(popup_id));
        ui.memory_mut(|memory| {
            if opening {
                memory.open_popup(popup_id);
            } else {
                memory.close_popup();
            }
        });
        if opening {
            // Always open on the month of the selected day.
            let month = first_of_month(date.unwrap_or(today));
            ui.memory_mut(|memory| memory.data.insert_temp(month_id, month));
        }
    }

    let mut month = ui
        .memory(|memory| memory.data.get_temp::<NaiveDate>(month_id))
        .unwrap_or_else(|| first_of_month(date.unwrap_or(today)));

    egui::popup_below_widget(
        ui,
        popup_id,
        &response,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            ui.set_width(POPUP_WIDTH - 8.0);

            ui.horizontal(|ui| {
                ui_kit::title(ui, month.format("%B %Y").to_string(), 11.5);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui_kit::text_button(ui, ">", false)
                        .on_hover_text("next month")
                        .clicked()
                    {
                        if let Some(next) = month.checked_add_months(Months::new(1)) {
                            month = next;
                        }
                    }
                    if ui_kit::text_button(ui, "<", false)
                        .on_hover_text("previous month")
                        .clicked()
                    {
                        if let Some(previous) = month.checked_sub_months(Months::new(1)) {
                            month = previous;
                        }
                    }
                });
            });
            ui.add_space(2.0);

            ui.horizontal(|ui| {
                for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                    ui.add(
                        Button::new(RichText::new(name).size(9.0).color(theme::text_faint()))
                            .frame(false)
                            .min_size(egui::vec2(CELL_WIDTH, 14.0)),
                    );
                }
            });

            let lead = month.weekday().num_days_from_monday() as i64;
            let days = days_in_month(month) as i64;
            for week in 0..6 {
                if week * 7 >= lead + days {
                    break;
                }
                ui.horizontal(|ui| {
                    for slot in 0..7 {
                        let number = week * 7 + slot - lead + 1;
                        if number < 1 || number > days {
                            ui.allocate_exact_size(
                                egui::vec2(CELL_WIDTH, 20.0),
                                egui::Sense::hover(),
                            );
                            continue;
                        }
                        let day = month.with_day(number as u32).unwrap_or(month);
                        let selected = *date == Some(day);
                        if cell(ui, &number.to_string(), selected, day == today, CELL_WIDTH)
                            .clicked()
                        {
                            *date = Some(day);
                            changed = true;
                            close = true;
                        }
                    }
                });
            }

            ui.add_space(4.0);
            ui_kit::hairline(ui);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui_kit::text_button(ui, "today", false).clicked() {
                    *date = Some(today);
                    month = first_of_month(today);
                    changed = true;
                    close = true;
                }
                if allow_clear && date.is_some() && ui_kit::text_button(ui, "clear", false).clicked()
                {
                    *date = None;
                    changed = true;
                    close = true;
                }
            });
        },
    );

    ui.memory_mut(|memory| memory.data.insert_temp(month_id, month));
    if close {
        ui.memory_mut(|memory| memory.close_popup());
    }
    response.on_hover_text("click to pick a date");
    changed
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

fn days_in_month(month: NaiveDate) -> u32 {
    let next = month
        .checked_add_months(Months::new(1))
        .unwrap_or(month);
    (next - month).num_days() as u32
}

/// One grid cell: an hour, a minute or a day.
fn cell(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    today: bool,
    width: f32,
) -> egui::Response {
    let color = if selected {
        theme::on_brand()
    } else if today {
        theme::accent_text()
    } else {
        theme::text_dim()
    };
    let fill = if selected {
        theme::accent()
    } else if today {
        theme::bg_selected()
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.add(
        Button::new(RichText::new(label).size(10.5).monospace().color(color))
            .min_size(egui::vec2(width, 20.0))
            .fill(fill)
            .stroke(Stroke::NONE)
            .rounding(theme::radius_chip()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect};

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()
    }

    fn draw(
        ctx: &egui::Context,
        date: &mut Option<NaiveDate>,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(500.0, 600.0)));
        input.events = events;
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                date_picker(ui, date);
            });
        })
    }

    fn text_pos(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
    }

    fn click(
        ctx: &egui::Context,
        date: &mut Option<NaiveDate>,
        at: egui::Pos2,
    ) -> egui::FullOutput {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        draw(ctx, date, vec![egui::Event::PointerMoved(at)]);
        draw(ctx, date, vec![press(true)]);
        draw(ctx, date, vec![press(false)])
    }

    #[test]
    fn the_wheel_steps_the_time_in_five_minutes() {
        assert_eq!(stepped(600, 40.0), 605);
        assert_eq!(stepped(600, -40.0), 595);
        assert_eq!(stepped(0, -40.0), 0);
        assert_eq!(stepped(1439, 40.0), 1439);
    }

    #[test]
    fn the_month_grid_starts_on_a_monday() {
        // 1 December 2026 is a Tuesday, so the month starts in the second cell.
        let month = date();
        let first = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        assert_eq!(first.weekday().num_days_from_monday(), 1);
        assert_eq!(days_in_month(month), 31);
        assert_eq!(days_in_month(NaiveDate::from_ymd_opt(2028, 2, 1).unwrap()), 29);
        assert_eq!(
            first_of_month(month),
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap()
        );
    }

    #[test]
    fn clicking_a_day_sets_the_date() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut picked = Some(date());

        let button = text_pos(&draw(&ctx, &mut picked, Vec::new()), "Sat 05 Dec 2026")
            .expect("the picker button is drawn");
        click(&ctx, &mut picked, button);
        // A popup is laid out for the following pass, like every other egui popup.
        let opened = draw(&ctx, &mut picked, Vec::new());
        assert!(
            text_pos(&opened, "December 2026").is_some(),
            "the month calendar is open"
        );

        let day = text_pos(&opened, "15").expect("the 15th is drawn");
        click(&ctx, &mut picked, day);
        assert_eq!(picked, Some(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()));

        let picked_up = draw(&ctx, &mut picked, Vec::new());
        assert!(
            text_pos(&picked_up, "Tue 15 Dec 2026").is_some(),
            "the button shows the picked day"
        );
    }
}

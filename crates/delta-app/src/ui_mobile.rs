//! The phone layout: one pane at a time, the vault tree in a drawer, bottom
//! navigation for the five screens, and no assistant.
//!
//! The desktop keeps its own shell in `app.rs`. Nothing here runs on the
//! desktop unless `DELTA_MOBILE` is set, which is only how the layout is
//! developed and tested on a workstation.

use crate::app::{Mode, Tone, VaultApp};
use crate::theme;
use crate::ui_kit;
use delta_core::Vault;
use egui::{Align, Align2, Layout, RichText, Rounding, Sense, Stroke, Vec2};
use std::sync::atomic::{AtomicU32, Ordering};

/// True when this build draws the phone layout.
pub fn active() -> bool {
    cfg!(target_os = "android") || std::env::var_os("DELTA_MOBILE").is_some()
}

/// Clearance for the Android status bar and the navigation bar, in points.
/// The Android entry point measures the real window insets and stores them
/// here; the defaults are only used until (or unless) that happens.
static SAFE_TOP: AtomicU32 = AtomicU32::new(24.0f32.to_bits());
static SAFE_BOTTOM: AtomicU32 = AtomicU32::new(20.0f32.to_bits());
/// How much of the window the open keyboard covers, in points.
static KEYBOARD: AtomicU32 = AtomicU32::new(0.0f32.to_bits());

/// Called by the Android entry point with the measured window insets.
pub fn set_safe_insets(top: f32, bottom: f32) {
    SAFE_TOP.store(top.clamp(0.0, 96.0).to_bits(), Ordering::Relaxed);
    SAFE_BOTTOM.store(bottom.clamp(0.0, 96.0).to_bits(), Ordering::Relaxed);
}

/// Called by the Android entry point when the keyboard opens or closes.
pub fn set_keyboard(height: f32) {
    KEYBOARD.store(height.clamp(0.0, 800.0).to_bits(), Ordering::Relaxed);
}

/// The height the open keyboard covers. Zero when it is closed.
pub fn keyboard() -> f32 {
    f32::from_bits(KEYBOARD.load(Ordering::Relaxed))
}

/// The space a control floating at the bottom of the screen must leave free:
/// the open keyboard, or the bottom bar while the keyboard is closed.
pub fn bottom_clearance() -> f32 {
    let keyboard = keyboard();
    if keyboard > 20.0 {
        keyboard
    } else {
        NAV + safe_bottom()
    }
}

/// The system bar clearance, as last measured.
pub fn safe_insets() -> (f32, f32) {
    (safe_top(), safe_bottom())
}

/// The safe area for pages that draw outside the phone shell, such as the
/// first-start welcome page.
pub fn safe_areas() -> (f32, f32) {
    (safe_top(), safe_bottom())
}

fn safe_top() -> f32 {
    f32::from_bits(SAFE_TOP.load(Ordering::Relaxed))
}

fn safe_bottom() -> f32 {
    f32::from_bits(SAFE_BOTTOM.load(Ordering::Relaxed))
}

/// Height of the title bar and of the bottom bar, before the safe areas.
const BAR: f32 = 48.0;
const NAV: f32 = 56.0;

/// The shell's own state: whether the vault drawer is open.
#[derive(Default)]
pub struct MobileState {
    pub drawer: bool,
}

pub fn update(app: &mut VaultApp, ctx: &egui::Context, vault: &Vault) {
    // A phone shows one document at a time: no split, and the file tree lives
    // behind the drawer button instead of holding a column open.
    app.docs.split = false;
    app.docs.split_doc = None;
    app.docs.compact = true;
    // There is no local model on a phone, so the assistant has no home here.
    app.chat.open = false;

    back_button(app, ctx);

    // While the keyboard is up it covers the bottom of the window, so the bar
    // would sit underneath it. Give the editor that space instead, and stop
    // the page above the keyboard so the last line can still be reached. The
    // bar hides only for the keyboard: hiding it on focus made it jump up and
    // down every time the caret moved into or out of a field.
    let keyboard = keyboard();
    app_bar(app, ctx);
    // A reading that flickers between zero and a few points must not make the
    // bar appear and disappear, so only a real keyboard hides it.
    if keyboard <= 20.0 {
        nav_bar(app, ctx);
    }
    drawer(app, ctx, vault);

    let bottom = if keyboard > 0.0 { keyboard + 6.0 } else { 6.0 };
    egui::CentralPanel::default()
        .frame(
            egui::Frame::none().fill(theme::bg_app()).inner_margin(egui::Margin {
                left: 10.0,
                right: 10.0,
                top: 6.0,
                bottom,
            }),
        )
        .show(ctx, |ui| content(app, ui, vault));

    status_toast(app, ctx);
}

/// The Android back gesture arrives as Escape. It closes what is open rather
/// than dropping the user out of the app.
fn back_button(app: &mut VaultApp, ctx: &egui::Context) {
    if ctx.memory(|memory| memory.focused()).is_some() {
        return;
    }
    if !ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        return;
    }
    if app.mobile.drawer {
        app.mobile.drawer = false;
    } else if app.show_vault_panel {
        app.show_vault_panel = false;
    } else if app.mode != Mode::Vault {
        app.switch_mode(Mode::Vault);
    }
}

/// The bar at the top: the drawer, what is open, and one action.
fn app_bar(app: &mut VaultApp, ctx: &egui::Context) {
    egui::TopBottomPanel::top("mobile_bar")
        .exact_height(BAR + safe_top())
        .frame(
            egui::Frame::none()
                .fill(theme::bg_panel())
                .inner_margin(egui::Margin {
                    left: 8.0,
                    right: 8.0,
                    top: safe_top(),
                    bottom: 0.0,
                }),
        )
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                // The mark, so the app carries its own logo on the phone too.
                let (mark, _) =
                    ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
                crate::logo::draw(ui.painter(), mark, theme::accent(), theme::bg_panel());
                ui.add_space(2.0);

                if touch_button(ui, ui_kit::Icon::Panel, "notes and folders").clicked() {
                    app.mobile.drawer = !app.mobile.drawer;
                }

                // The bar names the file while writing, and the screen otherwise.
                let title = if app.mode == Mode::Vault {
                    app.docs
                        .active_doc()
                        .map(|doc| app.docs.tab_title(doc).0)
                        .unwrap_or_else(|| "Notes".to_string())
                } else {
                    mode_title(app.mode).to_string()
                };
                // The title gets whatever the two buttons leave, and is cut
                // with an ellipsis rather than pushing them off the screen.
                let gap = ui.spacing().item_spacing.x;
                let title_width = (ui.available_width() - 44.0 - gap).max(60.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(title_width, 40.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(title).size(14.0).color(theme::text()))
                                .truncate(),
                        );
                    },
                );

                if touch_button(ui, ui_kit::Icon::Plus, "new note").clicked() {
                    new_note(app);
                }
            });
        });
}

/// A new note in the vault's `notes/` folder, opened straight away.
fn new_note(app: &mut VaultApp) {
    let Some(vault) = app.vault.clone() else {
        return;
    };
    match delta_core::notes::create_note(&vault, "Untitled", "# Untitled\n\n") {
        Ok(path) => {
            app.explorer.refresh(&vault);
            match app.docs.open_note(&vault, path) {
                Ok(()) => {
                    app.mode = Mode::Vault;
                    app.status.ok("Note created");
                }
                Err(err) => app.status.err(err),
            }
        }
        Err(err) => app.status.err(err.to_string()),
    }
}

/// One tab of the bottom bar.
struct NavItem {
    mode: Mode,
    icon: ui_kit::Icon,
    label: &'static str,
}

const NAV_ITEMS: [NavItem; 5] = [
    NavItem {
        mode: Mode::Vault,
        icon: ui_kit::Icon::Note,
        label: "Notes",
    },
    NavItem {
        mode: Mode::Kanban,
        icon: ui_kit::Icon::Check,
        label: "Board",
    },
    NavItem {
        mode: Mode::Calendar,
        icon: ui_kit::Icon::Calendar,
        label: "Calendar",
    },
    NavItem {
        mode: Mode::Graph,
        icon: ui_kit::Icon::Graph,
        label: "Graph",
    },
    NavItem {
        mode: Mode::Settings,
        icon: ui_kit::Icon::Settings,
        label: "Settings",
    },
];

/// The bar at the bottom: every screen, one tap away.
fn nav_bar(app: &mut VaultApp, ctx: &egui::Context) {
    egui::TopBottomPanel::bottom("mobile_nav")
        .exact_height(NAV + safe_bottom())
        .frame(
            egui::Frame::none()
                .fill(theme::bg_panel())
                .inner_margin(egui::Margin {
                    left: 6.0,
                    right: 6.0,
                    top: 4.0,
                    bottom: safe_bottom(),
                }),
        )
        .show(ctx, |ui| {
            let width = ui.available_width() / NAV_ITEMS.len() as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for item in &NAV_ITEMS {
                    let selected = app.mode == item.mode;
                    if nav_tab(ui, width, item.icon, item.label, selected).clicked() {
                        app.switch_mode(item.mode);
                    }
                }
            });
        });
}

/// A bottom-bar tab: icon over label, painted into an exact cell so it can
/// never overlap its neighbours.
fn nav_tab(
    ui: &mut egui::Ui,
    width: f32,
    icon: ui_kit::Icon,
    label: &str,
    selected: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, NAV - 8.0), Sense::click());
    let color = if selected {
        theme::accent_text()
    } else {
        theme::text_dim()
    };
    if selected {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_selected());
    } else if response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_active());
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_hover());
    }
    let glyph = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + 15.0),
        Vec2::splat(18.0),
    );
    ui_kit::draw_icon(ui.painter(), glyph, icon, color);
    ui.painter().text(
        egui::pos2(rect.center().x, rect.bottom() - 3.0),
        Align2::CENTER_BOTTOM,
        label,
        egui::FontId::proportional(11.0),
        color,
    );
    response
}

/// Problems, as a short notice under the title bar. Saves stay quiet: on a
/// phone a permanent footer strip only eats the screen and crowds the bottom
/// bar.
fn status_toast(app: &mut VaultApp, ctx: &egui::Context) {
    use std::time::Duration;

    if app.status.text == "Ready" || app.status.tone == Tone::Ok {
        return;
    }
    if app.status.at.elapsed() > Duration::from_secs(6) {
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(250));

    let text = app.status.text.clone();
    let tone = app.status.tone.color();
    let width = (ctx.screen_rect().width() - 20.0).max(120.0);
    egui::Area::new(egui::Id::new("mobile-toast"))
        .fixed_pos(egui::pos2(10.0, safe_top() + BAR + 8.0))
        .order(egui::Order::Foreground)
        .interactable(false)
        .show(ctx, |ui| {
            // Floating toast: the one shared elevation, hairline and status dot.
            egui::Frame::none()
                .fill(theme::bg_elevated())
                .stroke(Stroke::new(1.0, theme::line_soft()))
                .rounding(theme::radius_floating())
                .shadow(theme::floating_shadow())
                .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                .show(ui, |ui| {
                    ui.set_max_width(width);
                    ui.horizontal(|ui| {
                        ui_kit::status_dot(ui, tone);
                        ui.add(
                            egui::Label::new(
                                RichText::new(text)
                                    .size(10.5)
                                    .color(theme::text()),
                            )
                            .truncate(),
                        );
                    });
                });
        });
}

/// The whole screen's content for the current mode.
fn content(app: &mut VaultApp, ui: &mut egui::Ui, vault: &Vault) {
    match app.mode {
        Mode::Vault => {
            let action = app.docs.show(ui, vault);
            if action.open_calendar {
                app.switch_mode(Mode::Calendar);
            }
            if action.tree_changed {
                app.explorer.refresh(vault);
            }
        }
        Mode::Graph => {
            if let Some(path) = app.graph.show(ui, vault, &app.settings.prefs) {
                match app.docs.open_note(vault, path) {
                    Ok(()) => {
                        app.mode = Mode::Vault;
                        app.status.ok("Opened from the graph");
                    }
                    Err(err) => app.status.err(err),
                }
            }
        }
        Mode::Kanban => crate::ui_kanban::show(ui, vault, &mut app.docs, &mut app.kanban),
        Mode::Calendar => {
            if let Some(date) = crate::ui_calendar::show(ui, vault, &mut app.calendar, &mut app.status)
            {
                app.docs.open_journal(vault, date);
                app.mode = Mode::Vault;
            }
        }
        Mode::Settings => crate::ui_settings::page(app, ui),
    }
}

/// The vault tree, as a real panel: opening it narrows the page instead of
/// covering it, so nothing has to guess at overlay geometry.
fn drawer(app: &mut VaultApp, ctx: &egui::Context, vault: &Vault) {
    if !app.mobile.drawer {
        return;
    }

    let screen = ctx.screen_rect();
    let width = (screen.width() * 0.86).min(360.0).max(220.0);
    let mut close = false;

    egui::SidePanel::left("mobile_drawer")
        .resizable(false)
        .exact_width(width)
        .frame(
            egui::Frame::none()
                .fill(theme::bg_panel())
                .inner_margin(egui::Margin {
                    left: 10.0,
                    right: 10.0,
                    top: 4.0,
                    bottom: 6.0,
                }),
        )
        .show(ctx, |ui| {
            // The vault switcher sits at the foot of the drawer, the way
            // Obsidian puts it in the sidebar.
            egui::TopBottomPanel::bottom("mobile_vault_switch")
                .frame(
                    egui::Frame::none()
                        .fill(theme::bg_panel())
                        .inner_margin(egui::Margin {
                            left: 0.0,
                            right: 0.0,
                            top: 6.0,
                            bottom: 0.0,
                        }),
                )
                .show_inside(ui, |ui| {
                    crate::ui_vaults::switcher(app, ui, vault, true);
                });
            ui.horizontal(|ui| {
                ui_kit::title(ui, "Vault", 15.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if touch_button(ui, ui_kit::Icon::Close, "close the tree").clicked() {
                        app.mobile.drawer = false;
                    }
                });
            });
            ui.add_space(2.0);
            ui_kit::hairline(ui);
            ui.add_space(6.0);

            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                app.explorer.ensure(vault);
                let outcome = app.explorer.show(ui, vault, &app.docs, &mut app.status);
                // Picking a file closes the drawer, so the page is visible again.
                close = outcome.open.is_some();
                app.apply_explorer(outcome, vault);

                if let Some(err) = app.explorer.error.clone() {
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(
                        RichText::new(err).size(10.5).color(theme::danger()),
                    ));
                }
            });
        });

    if close {
        app.mobile.drawer = false;
    }
}

/// A 44×44 icon button: the desktop one is 18×18, too small for a fingertip.
fn touch_button(ui: &mut egui::Ui, icon: ui_kit::Icon, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    if response.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_selected());
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_hover());
    }
    let glyph = egui::Rect::from_center_size(rect.center(), Vec2::splat(19.0));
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
    response.on_hover_text(tooltip)
}

/// The name the top bar and the bottom tabs use for a screen.
fn mode_title(mode: Mode) -> &'static str {
    match mode {
        Mode::Vault => "Notes",
        Mode::Kanban => "Board",
        Mode::Calendar => "Calendar",
        Mode::Graph => "Graph",
        Mode::Settings => "Settings",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_calendar::CalendarView;
    use crate::ui_settings::Section;

    const PHONE: Vec2 = Vec2::new(411.0, 914.0);
    const SMALL: Vec2 = Vec2::new(360.0, 740.0);
    /// A phone with the display size turned up: the narrowest layout Android
    /// still reports.
    const TINY: Vec2 = Vec2::new(320.0, 640.0);

    fn input(size: Vec2) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        }
    }

    fn boot(tag: &str) -> (VaultApp, Vault) {
        let root = std::env::temp_dir().join(format!("delta-mobile-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("temp vault");
        let vault = Vault::open(&root).expect("vault");
        let mut app = VaultApp::new_bare(Some(root.clone()));
        // Tests draw the phone shell whatever the host is.
        app.mobile_layout = true;
        // A saved preference can open the assistant; the phone never draws it.
        app.chat.open = false;
        (app, vault)
    }

    fn open_note(app: &mut VaultApp, vault: &Vault) {
        let path = delta_core::notes::create_note(
            vault,
            "Phone note",
            "# Phone note\n\nA body long enough to wrap on a narrow screen, with a\nsecond line.\n",
        )
        .expect("note");
        app.docs.open_note(vault, path).expect("open note");
    }

    /// What one frame painted: every text with its box, and the box of every
    /// filled shape (panels, buttons, cards, sliders), both clipped to the
    /// region they were drawn in.
    struct Painted {
        texts: Vec<(String, egui::Rect)>,
        shapes: Vec<egui::Rect>,
    }

    fn draw(ctx: &egui::Context, app: &mut VaultApp, vault: &Vault, size: Vec2) -> Painted {
        let _ = ctx.run(input(size), |ctx| update(app, ctx, vault));
        let output = ctx.run(input(size), |ctx| update(app, ctx, vault));
        let mut texts = Vec::new();
        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            match &clipped.shape {
                egui::Shape::Text(text) => {
                    let rect = egui::Rect::from_min_size(text.pos, text.galley.size())
                        .intersect(clipped.clip_rect);
                    if rect.width() > 0.5 && rect.height() > 0.5 {
                        texts.push((text.galley.job.text.clone(), rect));
                    }
                }
                shape => {
                    let rect = shape.visual_bounding_rect().intersect(clipped.clip_rect);
                    if rect.width() > 0.5 && rect.height() > 0.5 {
                        shapes.push(rect);
                    }
                }
            }
        }
        Painted { texts, shapes }
    }

    fn draw_phone(
        ctx: &egui::Context,
        app: &mut VaultApp,
        vault: &Vault,
        size: Vec2,
        tag: &str,
    ) -> Vec<(String, egui::Rect)> {
        let painted = draw(ctx, app, vault, size);
        let texts = painted.texts;
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        for (text, rect) in &texts {
            assert!(
                rect.left() >= screen.left() - 0.5 && rect.right() <= screen.right() + 0.5,
                "{tag}: {text:?} runs off the side at {rect:?}"
            );
            assert!(
                rect.top() >= screen.top() - 0.5 && rect.bottom() <= screen.bottom() + 0.5,
                "{tag}: {text:?} runs off the bottom at {rect:?}"
            );
        }
        for rect in &painted.shapes {
            assert!(
                rect.left() >= screen.left() - 1.0 && rect.right() <= screen.right() + 1.0,
                "{tag}: a painted box runs off the side at {rect:?}"
            );
            assert!(
                rect.top() >= screen.top() - 1.0 && rect.bottom() <= screen.bottom() + 1.0,
                "{tag}: a painted box runs off the bottom at {rect:?}"
            );
        }
        for i in 0..texts.len() {
            for j in (i + 1)..texts.len() {
                let overlap = texts[i].1.intersect(texts[j].1);
                assert!(
                    overlap.width() <= 1.0 || overlap.height() <= 1.0,
                    "{tag}: {:?} at {:?} overlaps {:?} at {:?}",
                    texts[i].0,
                    texts[i].1,
                    texts[j].0,
                    texts[j].1
                );
            }
        }
        texts
    }

    fn ctx() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::install_compact(&ctx);
        ctx
    }

    /// Every screen, at a phone size and at a small-phone size, with the
    /// painted text kept inside the screen and off every other text.
    #[test]
    fn every_screen_reflows_to_a_phone() {
        for (size, label) in [(PHONE, "nord"), (SMALL, "small"), (TINY, "tiny")] {
            let ctx = ctx();
            let (mut app, vault) = boot(&format!("screens-{label}"));
            open_note(&mut app, &vault);

            for mode in [
                Mode::Vault,
                Mode::Kanban,
                Mode::Calendar,
                Mode::Graph,
                Mode::Settings,
            ] {
                app.switch_mode(mode);
                draw_phone(&ctx, &mut app, &vault, size, &format!("{label}/{mode:?}"));
            }

            for view in [CalendarView::Month, CalendarView::Week, CalendarView::Day] {
                app.switch_mode(Mode::Calendar);
                app.calendar.set_view(view);
                draw_phone(
                    &ctx,
                    &mut app,
                    &vault,
                    size,
                    &format!("{label}/calendar-{view:?}"),
                );
            }

            app.switch_mode(Mode::Settings);
            for section in [
                Section::Vault,
                Section::Editor,
                Section::Sync,
                Section::Graph,
                Section::About,
            ] {
                app.settings.section = section;
                draw_phone(
                    &ctx,
                    &mut app,
                    &vault,
                    size,
                    &format!("{label}/settings-{section:?}"),
                );
            }

            // The journal day has its own header row, and the app opens on it.
            app.switch_mode(Mode::Vault);
            app.docs
                .open_journal(&vault, chrono::Local::now().date_naive());
            draw_phone(&ctx, &mut app, &vault, size, &format!("{label}/journal"));

            // The drawer narrows the page instead of covering it.
            app.mobile.drawer = true;
            let texts = draw_phone(&ctx, &mut app, &vault, size, &format!("{label}/drawer"));
            assert!(
                texts.iter().any(|(text, _)| text == "Notes"),
                "the drawer lists the notes folder, painted: {:?}",
                texts.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>()
            );
        }
    }

    /// The markdown tools share one row and leave most of the screen to the
    /// editor: they used to stack into a column that filled the page.
    #[test]
    fn the_markup_tools_are_one_row() {
        let (mut app, vault) = boot("tools");
        open_note(&mut app, &vault);
        let ctx = ctx();
        let texts = draw(&ctx, &mut app, &vault, PHONE).texts;

        let tools: Vec<egui::Rect> = texts
            .iter()
            .filter(|(text, _)| {
                matches!(
                    text.as_str(),
                    "B" | "I" | "S" | "H" | "H2" | "•" | "1." | "[]" | ">" | "`" | "```" | "link"
                )
            })
            .map(|(_, rect)| *rect)
            .collect();
        // The row scrolls, so only the tools that fit are painted; all of the
        // ones that are painted must be on one line.
        assert!(
            tools.len() >= 8,
            "most markdown tools are painted, got {}",
            tools.len()
        );

        let top = tools.iter().map(|rect| rect.top()).fold(f32::MAX, f32::min);
        let bottom = tools.iter().map(|rect| rect.bottom()).fold(0.0, f32::max);
        assert!(
            bottom - top < 50.0,
            "the tools should share one row, but they span {top}..{bottom}"
        );

        // The editor's own text must start well above half the screen.
        let editor = texts
            .iter()
            .find(|(text, _)| text.contains("A body long enough"))
            .map(|(_, rect)| *rect)
            .expect("the note body is painted");
        assert!(
            editor.top() < PHONE.y * 0.45,
            "the editor starts too low at y {}, leaving one line on a phone",
            editor.top()
        );
    }

    #[test]
    fn the_bottom_bar_offers_every_screen() {
        let (mut app, vault) = boot("nav");
        let ctx = ctx();
        let texts = draw(&ctx, &mut app, &vault, PHONE).texts;
        for label in ["Notes", "Board", "Calendar", "Graph", "Settings"] {
            assert!(
                texts.iter().any(|(text, _)| text == label),
                "the bottom bar should offer {label}, painted: {:?}",
                texts.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn the_phone_journal_has_touch_controls() {
        let (mut app, vault) = boot("journal-touch");
        let ctx = ctx();
        app.docs
            .open_journal(&vault, chrono::Local::now().date_naive());
        let texts = draw(&ctx, &mut app, &vault, PHONE).texts;
        for label in ["Add todo", "Open calendar"] {
            assert!(
                texts.iter().any(|(text, _)| text == label),
                "the phone journal should paint {label}: {:?}",
                texts.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>()
            );
        }
        for word in ["morning", "todos"] {
            assert!(
                texts
                    .iter()
                    .any(|(text, _)| text.to_lowercase().contains(word)),
                "the phone journal should paint {word}"
            );
        }
    }

    #[test]
    fn the_drawer_has_the_vault_switcher() {
        let (mut app, vault) = boot("switch-row");
        let ctx = ctx();
        app.mobile.drawer = true;
        let texts = draw(&ctx, &mut app, &vault, PHONE).texts;
        assert!(
            texts.iter().any(|(text, _)| text == "switch vault"),
            "the drawer ends with the vault switcher: {:?}",
            texts.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>()
        );

        // The switcher opens the picker over the page, from the top of the screen.
        app.mobile.drawer = false;
        app.show_vault_panel = true;
        let _ = ctx.run(input(PHONE), |ctx| crate::ui_vaults::overlay(&mut app, ctx));
        let output = ctx.run(input(PHONE), |ctx| crate::ui_vaults::overlay(&mut app, ctx));
        let mut title_top = None;
        let mut has_close = false;
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                if text.galley.job.text == "Vaults" {
                    title_top = Some(text.pos.y);
                }
                if text.galley.job.text == "Close" {
                    has_close = true;
                }
            }
        }
        let top = title_top.expect("the picker title is painted");
        assert!(top < 80.0, "the picker starts at the top, not below the screen: y={top}");
        assert!(has_close, "the picker has its close button");
    }

    #[test]
    fn first_start_offers_vault_setup_and_browses_folders() {
        let (mut app, _vault) = boot("welcome");
        let ctx = ctx();
        app.vault = None;
        app.recents.clear();
        app.startup_error = None;
        app.vaults.reset();

        let draw_welcome = |app: &mut VaultApp, events: Vec<egui::Event>| {
            let mut raw = input(PHONE);
            raw.events = events;
            let _ = ctx.run(raw, |ctx| crate::ui_vaults::welcome(app, ctx, true));
            let output = ctx.run(input(PHONE), |ctx| crate::ui_vaults::welcome(app, ctx, true));
            output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.job.text.clone(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                    )),
                    _ => None,
                })
                .collect::<Vec<(String, egui::Rect)>>()
        };

        let start = draw_welcome(&mut app, Vec::new());
        for label in ["Choose a vault to start.", "Open this folder", "Browse folders", "Create vault"] {
            assert!(
                start.iter().any(|(text, _)| text == label),
                "the welcome page should paint {label}: {:?}",
                start.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>()
            );
        }

        let pos = start
            .iter()
            .find(|(text, _)| text == "Browse folders")
            .map(|(_, rect)| rect.center())
            .expect("browse button");
        draw_welcome(&mut app, vec![egui::Event::PointerMoved(pos)]);
        draw_welcome(
            &mut app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
        );
        let after = draw_welcome(
            &mut app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        );
        assert!(
            after.iter().any(|(text, _)| text == "Use this folder"),
            "the folder browser opens: {:?}",
            after.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_phone_has_no_assistant() {
        let (mut app, vault) = boot("no-chat");
        let ctx = ctx();
        app.chat.open = true;
        let texts = draw(&ctx, &mut app, &vault, PHONE).texts;
        assert!(!app.chat.open, "the phone never opens the assistant");
        assert!(
            !texts
                .iter()
                .any(|(text, _)| text.to_lowercase().contains("assistant")),
            "no assistant text is painted on the phone"
        );

        app.switch_mode(Mode::Settings);
        let settings = draw(&ctx, &mut app, &vault, PHONE).texts;
        assert!(
            !settings
                .iter()
                .any(|(text, _)| text.to_lowercase().contains("assistant")),
            "the phone's settings page has no assistant section, painted: {:?}",
            settings.iter().map(|(text, _)| text.clone()).collect::<Vec<_>>()
        );
    }
}

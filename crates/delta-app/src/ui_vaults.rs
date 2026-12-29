//! Vault setup and switching: the welcome page on first start, the folder
//! browser, and the vault menu at the end of the sidebar.
//!
//! A vault is one folder on the device. The app keeps a short list of recent
//! vaults and opens the last one on the next start. Everything the graph,
//! journal and calendar show comes from the vault that is open now.

use crate::app::VaultApp;
use crate::theme;
use crate::ui_kit;
use delta_core::Vault;
use egui::{Align, Color32, Layout, RichText, Rounding, Sense, Stroke};
use std::path::{Path, PathBuf};

/// State of the vault picker overlay and the folder browser inside it.
#[derive(Default)]
pub struct VaultPicker {
    /// Folder the browser is showing; `None` when the browser is closed.
    pub dir: Option<PathBuf>,
    /// Name typed for a new vault.
    pub new_name: String,
    pub error: Option<String>,
}

impl VaultPicker {
    pub fn reset(&mut self) {
        self.dir = None;
        self.error = None;
        self.new_name.clear();
    }

    pub fn browsing(&self) -> bool {
        self.dir.is_some()
    }
}

/// The folder the app calls home: the private app folder on a phone, the
/// user's home folder on a desktop.
pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Folders offered with one tap in the browser.
fn places() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let home = home_dir();
    let app_label = if cfg!(target_os = "android") {
        "App folder"
    } else {
        "Home folder"
    };
    out.push((app_label.to_string(), home));
    if cfg!(target_os = "android") || crate::ui_mobile::active() {
        for (label, path) in [
            ("Internal storage", "/storage/emulated/0"),
            ("Documents", "/storage/emulated/0/Documents"),
            ("Downloads", "/storage/emulated/0/Download"),
        ] {
            let path = PathBuf::from(path);
            if path.is_dir() {
                out.push((label.to_string(), path));
            }
        }
    } else if let Some(docs) = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents")) {
        if docs.is_dir() {
            out.push(("Documents".to_string(), docs));
        }
    }
    out
}

/// Subfolders of `dir`, alphabetical. A folder that cannot be read gives a
/// short message instead of an empty list.
fn list_dirs(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|err| format!("Cannot read this folder: {err}"))?;
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            out.push((name, path));
        }
    }
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    Ok(out)
}

fn base_dir() -> PathBuf {
    home_dir()
}

fn new_vault_path(name: &str) -> PathBuf {
    let clean = name.trim();
    let clean = if clean.is_empty() { "My Notes" } else { clean };
    base_dir().join(clean)
}

/// A full-width, tall button: a fingertip target on a phone, a normal row on
/// a desktop.
fn row_button(ui: &mut egui::Ui, label: &str, sub: Option<&str>, primary: bool) -> egui::Response {
    let width = ui.available_width();
    let height = if sub.is_some() { 52.0 } else { 42.0 };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    // Flat list row: no box; hover and selected are ink steps.
    let fill = if primary {
        theme::bg_selected()
    } else if response.hovered() || response.is_pointer_button_down_on() {
        theme::bg_hover()
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, theme::radius_surface(), fill);
    let text_color = if primary { theme::text() } else { theme::text_dim() };
    let clip = rect.shrink2(egui::vec2(10.0, 4.0));
    let painter = painter.with_clip_rect(clip);
    match sub {
        Some(sub) => {
            painter.text(
                egui::pos2(rect.left() + 10.0, rect.top() + 16.0),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(12.0),
                text_color,
            );
            painter.text(
                egui::pos2(rect.left() + 10.0, rect.top() + 35.0),
                egui::Align2::LEFT_CENTER,
                sub,
                egui::FontId::proportional(9.5),
                theme::text_faint(),
            );
        }
        None => {
            painter.text(
                egui::pos2(rect.left() + 10.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(12.0),
                text_color,
            );
        }
    }
    response
}

/// The vault menu row that sits at the end of the sidebar and the drawer,
/// like Obsidian's vault switcher. One tap opens the picker.
pub fn switcher(app: &mut VaultApp, ui: &mut egui::Ui, vault: &Vault, phone: bool) {
    let width = ui.available_width();
    let height = if phone { 48.0 } else { 42.0 };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    let hot = response.hovered() || response.is_pointer_button_down_on();
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        theme::radius_surface(),
        if hot { theme::bg_hover() } else { Color32::TRANSPARENT },
    );
    let glyph = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 20.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    ui_kit::draw_icon(
        painter,
        glyph,
        ui_kit::Icon::ChevronDown,
        if hot { theme::text() } else { theme::text_dim() },
    );
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.top() + 15.0),
        egui::Align2::LEFT_CENTER,
        vault.name(),
        egui::FontId::proportional(12.5),
        theme::text(),
    );
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.top() + 31.0),
        egui::Align2::LEFT_CENTER,
        "switch vault",
        egui::FontId::proportional(9.5),
        theme::text_faint(),
    );
    if response.clicked() {
        app.show_vault_panel = true;
    }
    response.on_hover_text("switch to another vault");
}

/// The first-start page: no vault is open yet, so the user picks or creates
/// one. It fills the window (or the phone screen) and carries no editor.
pub fn welcome(app: &mut VaultApp, ctx: &egui::Context, phone: bool) {
    let mut picker = std::mem::take(&mut app.vaults);

    if phone {
        let (top, bottom) = crate::ui_mobile::safe_areas();
        egui::TopBottomPanel::top("welcome-safe-top")
            .exact_height(top)
            .frame(egui::Frame::none().fill(theme::bg_app()))
            .show(ctx, |_| {});
        egui::TopBottomPanel::bottom("welcome-safe-bottom")
            .exact_height(bottom)
            .frame(egui::Frame::none().fill(theme::bg_app()))
            .show(ctx, |_| {});
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::bg_app())
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("welcome-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        welcome_body(app, &mut picker, ui, true);
                        ui.add_space(20.0);
                    });
            });
    } else {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::bg_app())
                    .inner_margin(egui::Margin::symmetric(20.0, 16.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("welcome-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let roomy = (ui.available_width() - 560.0).max(0.0) * 0.5;
                        ui.horizontal(|ui| {
                            ui.add_space(roomy);
                            ui.vertical(|ui| {
                                ui.set_width(560.0f32.min(ui.available_width()));
                                welcome_body(app, &mut picker, ui, false);
                                ui.add_space(20.0);
                            });
                        });
                    });
            });
    }

    app.vaults = picker;
}

fn welcome_body(app: &mut VaultApp, picker: &mut VaultPicker, ui: &mut egui::Ui, phone: bool) {
    ui.add_space(if phone { 14.0 } else { 26.0 });
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), Sense::hover());
        crate::logo::draw(ui.painter(), mark, theme::accent(), theme::bg_app());
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui_kit::title(ui, "Delta", 22.0);
            ui_kit::meta(ui, "beta");
        });
    });
    ui.add_space(10.0);
    ui.label(
        RichText::new("Choose a vault to start.")
            .size(14.0)
            .color(theme::text()),
    );
    ui.add_space(2.0);
    ui.label(
        RichText::new(
            "A vault is a folder on this device. Your notes, journal days and calendar events stay inside it. The graph only shows the vault that is open.",
        )
        .size(11.0)
        .color(theme::text_dim()),
    );
    if let Some(err) = app.startup_error.clone() {
        ui.add_space(6.0);
        ui.label(RichText::new(err).size(10.5).color(theme::danger()));
    }
    if let Some(err) = picker.error.clone() {
        ui.add_space(6.0);
        ui.label(RichText::new(err).size(10.5).color(theme::danger()));
    }

    ui.add_space(14.0);
    picker_body(app, picker, ui, phone);
}

/// Recents, open-folder, browser and new-vault: shared by the welcome page
/// and the picker overlay.
fn picker_body(app: &mut VaultApp, picker: &mut VaultPicker, ui: &mut egui::Ui, phone: bool) {
    let recents: Vec<PathBuf> = app
        .recents
        .iter()
        .filter(|path| path.join(delta_core::vault::CONFIG_FILE).exists())
        .cloned()
        .collect();
    if !recents.is_empty() {
        ui_kit::section(ui, "Your vaults");
        ui.add_space(4.0);
        for path in recents {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
            let current = app
                .vault
                .as_ref()
                .is_some_and(|vault| vault.root() == path.as_path());
            let label = if current {
                format!("{name}  ·  open now")
            } else {
                name.clone()
            };
            if row_button(ui, &label, Some(&path.display().to_string()), current).clicked()
                && !current
            {
                open(app, picker, path);
                return;
            }
            ui.add_space(4.0);
        }
        ui.add_space(10.0);
    }

    if picker.browsing() {
        browser(app, picker, ui);
        return;
    }

    ui_kit::section(ui, "Open an existing folder");
    ui.add_space(4.0);
    if app.vault_input.trim().is_empty() {
        app.vault_input = base_dir().display().to_string();
    }
    ui.add(
        egui::TextEdit::singleline(&mut app.vault_input)
            .hint_text("Folder path")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let half = ((ui.available_width() - 8.0) * 0.5).max(70.0);
        let open_text = RichText::new("Open this folder").size(12.0).color(theme::on_brand());
        if ui
            .add_sized(
                egui::vec2(half, 42.0),
                egui::Button::new(open_text)
                    .fill(theme::accent())
                    .stroke(Stroke::NONE)
                    .rounding(theme::radius_sm()),
            )
            .clicked()
        {
            let path = PathBuf::from(app.vault_input.trim());
            if path.as_os_str().is_empty() {
                picker.error = Some("Type or choose a folder first.".to_string());
            } else {
                open(app, picker, path);
                return;
            }
        }
        let browse_text = RichText::new("Browse folders").size(12.0).color(theme::text());
        if ui
            .add_sized(
                egui::vec2(half, 42.0),
                egui::Button::new(browse_text)
                    .fill(theme::bg_control())
                    .stroke(Stroke::NONE)
                    .rounding(theme::radius_sm()),
            )
            .clicked()
        {
            picker.error = None;
            picker.dir = Some(if app.vault_input.trim().is_empty() {
                base_dir()
            } else {
                let path = PathBuf::from(app.vault_input.trim());
                if path.is_dir() {
                    path
                } else {
                    base_dir()
                }
            });
        }
    });

    ui.add_space(16.0);
    ui_kit::section(ui, "Create a new vault");
    ui.add_space(4.0);
    ui.add(
        egui::TextEdit::singleline(&mut picker.new_name)
            .hint_text("Vault name, for example My Notes")
            .desired_width(f32::INFINITY),
    );
    let target = new_vault_path(&picker.new_name);
    ui.add_space(3.0);
    ui.label(
        RichText::new(format!("It will be made in {}", target.display()))
            .size(9.5)
            .color(theme::text_faint()),
    );
    ui.add_space(5.0);
    let create_text = RichText::new("Create vault").size(12.0).color(theme::on_brand());
    if ui
        .add_sized(
            egui::vec2(ui.available_width(), 42.0),
            egui::Button::new(create_text)
                .fill(theme::accent())
                .stroke(Stroke::NONE)
                .rounding(theme::radius_sm()),
        )
        .clicked()
    {
        open(app, picker, target);
    }

    if !phone {
        ui.add_space(10.0);
        ui_kit::meta(
            ui,
            "The folder holds notes/, journal/ and calendar/. Any plain folder can become a vault.",
        );
    }
}

/// Open a folder as a vault and close the picker when it worked.
fn open(app: &mut VaultApp, picker: &mut VaultPicker, path: PathBuf) {
    picker.error = None;
    app.open_vault(path);
    if app.vault.is_some() && app.startup_error.is_none() {
        picker.reset();
        app.show_vault_panel = false;
    } else {
        picker.error = app
            .startup_error
            .clone()
            .or_else(|| Some("That folder could not be opened.".to_string()));
    }
}

/// The folder browser: places, the current folder, its subfolders, and the
/// buttons that pick it or make a new vault inside it.
fn browser(app: &mut VaultApp, picker: &mut VaultPicker, ui: &mut egui::Ui) {
    let dir = picker.dir.clone().unwrap_or_else(base_dir);

    ui.horizontal(|ui| {
        ui_kit::section(ui, "Folders");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let close = RichText::new("Close").size(12.0).color(theme::text_dim());
            if ui
                .add(
                    egui::Button::new(close)
                        .fill(theme::bg_control())
                        .stroke(Stroke::NONE)
                        .rounding(theme::radius_sm())
                        .min_size(egui::vec2(0.0, 38.0)),
                )
                .clicked()
            {
                picker.dir = None;
                picker.error = None;
            }
        });
    });
    ui.add_space(4.0);

    // Places: the app folder and, where the system allows it, the phone's
    // shared folders.
    let places = places();
    if places.len() > 1 {
        egui::ScrollArea::horizontal()
            .id_salt("vault-places")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (label, path) in places {
                        let selected = dir == path;
                        let text = RichText::new(label).size(11.5).color(if selected {
                            theme::text()
                        } else {
                            theme::text_dim()
                        });
                        if ui
                            .add(
                                egui::Button::new(text)
                                    .fill(if selected {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_control()
                                    })
                                    .stroke(Stroke::NONE)
                                    .rounding(theme::radius_sm())
                                    .min_size(egui::vec2(0.0, 38.0)),
                            )
                            .clicked()
                        {
                            picker.dir = Some(path);
                        }
                    }
                });
            });
        ui.add_space(4.0);
    }

    ui.add(
        egui::Label::new(
            RichText::new(dir.display().to_string())
                .size(10.0)
                .monospace()
                .color(theme::text_dim()),
        )
        .truncate(),
    );
    ui.add_space(4.0);

    let parent = dir.parent().map(|path| path.to_path_buf());
    ui.horizontal(|ui| {
        let gap = 6.0;
        let width = ((ui.available_width() - gap) * 0.5).max(70.0);
        if ui
            .add_sized(
                egui::vec2(width, 42.0),
                egui::Button::new(RichText::new("Up one level").size(12.0).color(theme::text_dim()))
                    .fill(theme::bg_control())
                    .stroke(Stroke::NONE)
                    .rounding(theme::radius_sm()),
            )
            .clicked()
        {
            if let Some(parent) = &parent {
                picker.dir = Some(parent.clone());
                picker.error = None;
            }
        }
        let use_text = RichText::new("Use this folder").size(12.0).color(theme::on_brand());
        if ui
            .add_sized(
                egui::vec2(width, 42.0),
                egui::Button::new(use_text)
                    .fill(theme::accent())
                    .stroke(Stroke::NONE)
                    .rounding(theme::radius_sm()),
            )
            .clicked()
        {
            open(app, picker, dir.clone());
            return;
        }
    });

    ui.add_space(8.0);
    ui_kit::hairline(ui);
    ui.add_space(6.0);

    egui::ScrollArea::vertical()
        .id_salt("vault-browser-dirs")
        .max_height(240.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            match list_dirs(&dir) {
                Ok(dirs) if dirs.is_empty() => {
                    ui_kit::meta(ui, "No folders inside this one.");
                }
                Ok(dirs) => {
                    for (name, path) in dirs {
                        if row_button(ui, &format!("{name}/"), None, false).clicked() {
                            picker.dir = Some(path);
                            picker.error = None;
                        }
                        ui.add_space(3.0);
                    }
                }
                Err(err) => {
                    ui.label(RichText::new(err).size(10.5).color(theme::danger()));
                    ui.add_space(4.0);
                    ui_kit::meta(ui, "You can still type a folder path on the vault page.");
                }
            }
        });

    ui.add_space(10.0);
    ui_kit::section(ui, "New vault inside this folder");
    ui.add_space(4.0);
    ui.add(
        egui::TextEdit::singleline(&mut picker.new_name)
            .hint_text("Vault name")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(5.0);
    let name = picker.new_name.trim();
    let name = if name.is_empty() { "My Notes" } else { name };
    let target = dir.join(name);
    let text = RichText::new("Create vault here").size(12.0).color(theme::on_brand());
    if ui
        .add_sized(
            egui::vec2(ui.available_width(), 42.0),
            egui::Button::new(text)
                .fill(theme::accent())
                .stroke(Stroke::NONE)
                .rounding(theme::radius_sm()),
        )
        .clicked()
    {
        open(app, picker, target);
    }
}

/// The vault picker over the open app, used to switch vaults. It covers the
/// whole window so nothing underneath can be tapped by accident.
pub fn overlay(app: &mut VaultApp, ctx: &egui::Context) {
    if !app.show_vault_panel {
        return;
    }
    let phone = app.mobile_layout || crate::ui_mobile::active();
    let mut picker = std::mem::take(&mut app.vaults);

    let screen = ctx.screen_rect();
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));

    egui::Area::new(egui::Id::new("vault-picker-overlay"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            // Swallow any tap on the background: the page underneath must not
            // react while the picker is open. Interaction only: reserving
            // space here would push the page below the screen.
            let bg = ui.interact(
                screen,
                egui::Id::new("vault-overlay-bg"),
                Sense::click_and_drag(),
            );
            let _ = bg;
            ui.painter()
                .rect_filled(screen, theme::radius_sm(), theme::bg_app());

            egui::Frame::none()
                .fill(theme::bg_app())
                .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                .show(ui, |ui| {
                    ui.set_min_size(screen.size() - egui::vec2(28.0, 20.0));
                    ui.set_max_width(screen.width() - 28.0);
                    ui.horizontal(|ui| {
                        ui_kit::title(ui, "Vaults", 17.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let text = RichText::new("Close")
                                .size(12.0)
                                .color(theme::text());
                            if ui
                                .add(
                                    egui::Button::new(text)
                                        .fill(theme::bg_control())
                                        .stroke(Stroke::NONE)
                                        .rounding(theme::radius_sm())
                                        .min_size(egui::vec2(0.0, 38.0)),
                                )
                                .clicked()
                            {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    if let Some(vault) = app.vault.clone() {
                        ui_kit::meta(
                            ui,
                            format!("Open now: {} · {}", vault.name(), vault.root().display()),
                        );
                    }
                    ui.add_space(4.0);
                    ui_kit::hairline(ui);
                    ui.add_space(6.0);
                    let height = (ui.available_height() - 4.0).max(120.0);
                    egui::ScrollArea::vertical()
                        .id_salt("vault-picker-scroll")
                        .max_height(height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            picker_body(app, &mut picker, ui, phone);
                            ui.add_space(16.0);
                        });
                });
        });

    if close {
        app.show_vault_panel = false;
        picker.reset();
    }
    app.vaults = picker;
}

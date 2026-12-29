//! The settings page: one place for the vault, the editor, the assistant, sync,
//! the knowledge graph and the shortcuts.
//!
//! App preferences live in `~/.config/delta/settings.json`, next to the
//! recents list, so they are shared by every vault and never inside one.

use crate::app::{Mode, VaultApp};
use crate::theme;
use crate::ui_kit;
use egui::RichText;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

fn default_autosave() -> u64 {
    600
}

fn default_graph_nodes() -> usize {
    400
}

fn default_true() -> bool {
    true
}

fn default_editor_font() -> f32 {
    13.0
}

fn default_ui_scale() -> f32 {
    1.0
}

/// Preferences that belong to the app rather than to one vault.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    /// How long the editor waits after the last keystroke before saving.
    #[serde(default = "default_autosave")]
    pub autosave_ms: u64,
    /// Upper bound on graph nodes, so a huge vault still draws instantly.
    #[serde(default = "default_graph_nodes")]
    pub graph_max_nodes: usize,
    /// Include notes that no other note links to.
    #[serde(default = "default_true")]
    pub graph_show_orphans: bool,
    /// Draw note names next to nodes.
    #[serde(default = "default_true")]
    pub graph_labels: bool,
    /// Note text size in points.
    #[serde(default = "default_editor_font")]
    pub editor_font_size: f32,
    /// Scale of the whole desktop interface (1.0 = 100%).
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Draw line numbers in the editor gutter.
    #[serde(default = "default_true")]
    pub line_numbers: bool,
    /// Color theme: Zed by default, or Tokyo Night / Ayu Dark.
    #[serde(default)]
    pub theme: theme::ThemeId,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            autosave_ms: default_autosave(),
            graph_max_nodes: default_graph_nodes(),
            graph_show_orphans: true,
            graph_labels: true,
            editor_font_size: default_editor_font(),
            ui_scale: default_ui_scale(),
            line_numbers: true,
            theme: theme::ThemeId::Zed,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Vault,
    Appearance,
    Editor,
    Assistant,
    Sync,
    Graph,
    About,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Section::Vault => "vault",
            Section::Appearance => "appearance",
            Section::Editor => "editor & files",
            Section::Assistant => "assistant",
            Section::Sync => "github sync",
            Section::Graph => "knowledge graph",
            Section::About => "about",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Section::Vault => "folder, recents, contents",
            Section::Appearance => "theme and colors",
            Section::Editor => "text, saving, panels",
            Section::Assistant => "model, sampling, context",
            Section::Sync => "repository and token",
            Section::Graph => "nodes, links, labels",
            Section::About => "shortcuts and paths",
        }
    }
}

const SECTIONS: [Section; 7] = [
    Section::Vault,
    Section::Appearance,
    Section::Editor,
    Section::Assistant,
    Section::Sync,
    Section::Graph,
    Section::About,
];

pub struct SettingsState {
    pub prefs: AppSettings,
    pub section: Section,
}

impl SettingsState {
    pub fn new() -> Self {
        Self {
            prefs: load(),
            section: Section::Vault,
        }
    }

    pub fn save(&self) {
        let path = path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.prefs) {
            let _ = std::fs::write(path, text);
        }
    }
}

fn path() -> PathBuf {
    crate::app::config_dir().join("settings.json")
}

fn load() -> AppSettings {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Sections the current build offers. A phone has no local model, so the
/// assistant's settings stay on the desktop.
fn sections(app: &VaultApp) -> Vec<Section> {
    SECTIONS
        .iter()
        .copied()
        .filter(|section| !(app.mobile_layout && *section == Section::Assistant))
        .collect()
}

/// The whole page: a section rail beside the content when there is room, and a
/// row of section buttons above it when there is not.
pub fn page(app: &mut VaultApp, ui: &mut egui::Ui) {
    let before = app.settings.prefs.clone();

    if app.mobile_layout && app.settings.section == Section::Assistant {
        app.settings.section = Section::Vault;
    }

    if ui.available_width() < 620.0 {
        page_stacked(app, ui);
    } else {
        page_wide(app, ui);
    }

    if app.settings.prefs != before {
        app.settings.save();
        app.docs.autosave_ms = app.settings.prefs.autosave_ms;
        if theme::current() != app.settings.prefs.theme {
            theme::set_theme(app.settings.prefs.theme);
            theme::refresh_style(ui.ctx());
        }
    }
}

fn body(app: &mut VaultApp, ui: &mut egui::Ui) {
    match app.settings.section {
        Section::Vault => vault(app, ui),
        Section::Appearance => appearance(app, ui),
        Section::Editor => editor(app, ui),
        Section::Assistant => assistant(app, ui),
        Section::Sync => sync(app, ui),
        Section::Graph => graph(app, ui),
        Section::About => about(app, ui),
    }
}

/// A narrow page: the sections become a scrollable row of buttons, and the
/// content takes the whole width underneath.
fn page_stacked(app: &mut VaultApp, ui: &mut egui::Ui) {
    // A fixed strip height: a bare ScrollArea in a vertical layout would grow
    // and starve the page below it.
    egui::ScrollArea::horizontal()
        .id_salt("settings-sections")
        .max_height(50.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for section in sections(app) {
                    let selected = app.settings.section == section;
                    let label = RichText::new(section.label()).size(12.0).color(if selected {
                        theme::text()
                    } else {
                        theme::text_dim()
                    });
                    let button = egui::Button::new(label)
                        .fill(if selected {
                            theme::bg_selected()
                        } else {
                            theme::bg_control()
                        })
                        .stroke(egui::Stroke::NONE)
                        .rounding(theme::radius_control());
                    if ui
                        .add(button.min_size(egui::vec2(0.0, 42.0)))
                        .clicked()
                    {
                        app.settings.section = section;
                    }
                }
            });
        });

    ui.add_space(6.0);
    ui_kit::hairline(ui);
    ui.add_space(6.0);

    egui::ScrollArea::vertical()
        .id_salt("settings-scroll-compact")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(app, ui);
            ui.add_space(24.0);
        });
}

/// A wide page: a section rail on the left, the chosen section on the right.
fn page_wide(app: &mut VaultApp, ui: &mut egui::Ui) {
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(178.0);
            ui_kit::section(ui, "settings");
            ui.add_space(6.0);
            for section in sections(app) {
                nav_row(app, ui, section);
            }
            ui.add_space(10.0);
            ui_kit::hairline(ui);
            ui.add_space(8.0);
            if ui
                .add(egui::Button::new(RichText::new("back to vault").size(10.0)).frame(false))
                .clicked()
            {
                app.mode = Mode::Vault;
            }
            ui_kit::meta(ui, "changes apply at once");
        });

        ui.add_space(14.0);
        // A full-height hairline, so the rail reads as its own column.
        let (line, _) = ui.allocate_exact_size(
            egui::vec2(1.0, ui.available_height()),
            egui::Sense::hover(),
        );
        ui.painter()
            .rect_filled(line, egui::Rounding::ZERO, theme::line_soft());
        ui.add_space(14.0);

        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 20.0).max(220.0));
            egui::ScrollArea::vertical()
                .id_salt("settings-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    body(app, ui);
                    ui.add_space(24.0);
                });
        });
    });
}

fn nav_row(app: &mut VaultApp, ui: &mut egui::Ui, section: Section) {
    let selected = app.settings.section == section;
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 32.0), egui::Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_selected());
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.top() + 4.0),
                egui::pos2(rect.left() + 2.0, rect.bottom() - 4.0),
            ),
            egui::Rounding::ZERO,
            theme::accent(),
        );
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_hover());
    }
    let painter = ui.painter();
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.center().y - 5.0),
        egui::Align2::LEFT_CENTER,
        section.label(),
        egui::FontId::proportional(11.5),
        if selected {
            theme::text()
        } else {
            theme::text_dim()
        },
    );
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.center().y + 7.0),
        egui::Align2::LEFT_CENTER,
        section.hint(),
        egui::FontId::proportional(9.0),
        theme::text_faint(),
    );
    if response.clicked() {
        app.settings.section = section;
    }
}

fn heading(ui: &mut egui::Ui, title: &str, description: &str) {
    ui_kit::title(ui, title, 15.0);
    ui.add_space(1.0);
    ui.label(RichText::new(description).size(10.5).color(theme::text_dim()));
    ui.add_space(8.0);
    ui_kit::hairline(ui);
    ui.add_space(10.0);
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(9.5).color(theme::text_faint()));
}

fn vault(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(
        ui,
        "Vault",
        "A vault is one folder of plain files: notes, a journal day per file, and calendar events.",
    );

    let Some(vault) = app.vault.clone() else {
        ui_kit::empty(ui, "No vault is open.");
        ui.add_space(6.0);
        if ui.button("open a vault…").clicked() {
            app.show_vault_panel = true;
        }
        return;
    };

    let notes = app
        .explorer
        .tree
        .first()
        .map(|entry| entry.count)
        .unwrap_or(0);
    let journals = app
        .explorer
        .tree
        .iter()
        .find(|entry| entry.key == "journal")
        .map(|entry| entry.count)
        .unwrap_or(0);

    // Flat vault facts: whitespace, no box inside the page.
    egui::Frame::none()
        .inner_margin(egui::Margin::symmetric(0.0, 4.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new("settings-vault")
                .num_columns(2)
                .spacing([16.0, 5.0])
                .show(ui, |ui| {
                    ui_kit::meta(ui, "name");
                    ui.label(RichText::new(vault.name()).size(11.5).color(theme::text()));
                    ui.end_row();
                    ui_kit::meta(ui, "folder");
                    ui.label(
                        RichText::new(vault.root().display().to_string())
                            .size(10.0)
                            .monospace()
                            .color(theme::text_dim()),
                    );
                    ui.end_row();
                    ui_kit::meta(ui, "notes");
                    ui.label(
                        RichText::new(notes.to_string())
                            .size(10.5)
                            .color(theme::text_dim()),
                    );
                    ui.end_row();
                    ui_kit::meta(ui, "journal days");
                    ui.label(
                        RichText::new(journals.to_string())
                            .size(10.5)
                            .color(theme::text_dim()),
                    );
                    ui.end_row();
                });
        });

    ui.add_space(12.0);
    ui_kit::group(ui, "switch vault", true, |ui| {
        note(
            ui,
            "Open another folder as a vault, or create a new one. Unsaved documents are written first.",
        );
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::singleline(&mut app.vault_input)
                .desired_width(f32::INFINITY)
                .hint_text("/home/you/Vault"),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("open folder").clicked() {
                let path = PathBuf::from(app.vault_input.trim());
                if path.as_os_str().is_empty() {
                    app.status.err("Enter a folder path first.");
                } else {
                    app.open_vault(path);
                }
            }
            if ui.button("all vaults…").clicked() {
                app.show_vault_panel = true;
            }
        });
        if let Some(err) = &app.startup_error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(10.0).color(theme::danger()));
        }

        if !app.recents.is_empty() {
            ui.add_space(8.0);
            ui_kit::section(ui, "recent");
            for path in app.recents.clone() {
                if ui
                    .selectable_label(
                        false,
                        RichText::new(path.display().to_string())
                            .size(10.5)
                            .color(theme::text_dim()),
                    )
                    .clicked()
                {
                    app.open_vault(path);
                }
            }
        }
    });

    ui.add_space(6.0);
    ui_kit::group(ui, "backup", true, |ui| {
        note(
            ui,
            "Each vault can be its own git repository and push to GitHub after every edit.",
        );
        ui.add_space(4.0);
        if ui.button("github sync settings").clicked() {
            app.settings.section = Section::Sync;
        }
    });
}

fn appearance(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(
        ui,
        "Appearance",
        "Pick a color theme. It applies at once to the whole app.",
    );

    ui_kit::group(ui, "theme", true, |ui| {
        for id in theme::ThemeId::ALL {
            let selected = app.settings.prefs.theme == id;
            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 62.0),
                egui::Sense::click(),
            );
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                app.settings.prefs.theme = id;
            }
            let hovered = response.hovered();

            let painter = ui.painter();
            let fill = if selected {
                theme::bg_selected()
            } else if hovered {
                theme::bg_hover()
            } else {
                theme::bg_control()
            };
            painter.rect_filled(rect, theme::radius_card(), fill);

            // A small preview in the theme's own inks: canvas, card, text
            // lines, accent and success dot.
            let preview = theme::palette_of(id);
            let swatch = egui::Rect::from_min_size(
                rect.min + egui::vec2(12.0, 14.0),
                egui::vec2(48.0, 34.0),
            );
            painter.rect_filled(swatch, theme::radius_control(), preview.bg_app);
            let card = egui::Rect::from_min_size(
                swatch.min + egui::vec2(7.0, 6.0),
                egui::vec2(34.0, 22.0),
            );
            painter.rect_filled(card, egui::Rounding::same(3.0), preview.bg_card);
            painter.rect_filled(
                egui::Rect::from_min_size(card.min + egui::vec2(5.0, 5.0), egui::vec2(18.0, 2.0)),
                egui::Rounding::same(1.0),
                preview.text,
            );
            painter.rect_filled(
                egui::Rect::from_min_size(card.min + egui::vec2(5.0, 10.0), egui::vec2(11.0, 2.0)),
                egui::Rounding::same(1.0),
                preview.text_dim,
            );
            painter.circle_filled(card.min + egui::vec2(9.0, 16.0), 2.5, preview.accent);
            painter.circle_filled(card.min + egui::vec2(17.0, 16.0), 2.5, preview.ok);

            let text_left = rect.left() + 70.0;
            painter.text(
                egui::pos2(text_left, rect.top() + 20.0),
                egui::Align2::LEFT_CENTER,
                id.label(),
                egui::FontId::proportional(13.5),
                theme::text(),
            );
            painter.text(
                egui::pos2(text_left, rect.top() + 40.0),
                egui::Align2::LEFT_CENTER,
                id.hint(),
                egui::FontId::proportional(10.0),
                theme::text_faint(),
            );

            let right = egui::pos2(rect.right() - 16.0, rect.center().y);
            if selected {
                painter.circle_filled(right, 4.5, theme::accent());
                painter.text(
                    egui::pos2(right.x - 12.0, right.y),
                    egui::Align2::RIGHT_CENTER,
                    "selected",
                    egui::FontId::proportional(10.5),
                    theme::accent_text(),
                );
            }
        }
        note(
            ui,
            "The theme changes text, surfaces, buttons and status inks across every page.",
        );
    });
}

fn editor(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(
        ui,
        "Editor & files",
        "Text size, saving, panels and the scale of the window.",
    );

    ui_kit::group(ui, "text", true, |ui| {
        let mut size = app.settings.prefs.editor_font_size;
        ui_kit::slider_row(ui, "editor font size", &format!("{size:.1} pt"), |ui| {
            ui.add(
                egui::Slider::new(&mut size, 10.0..=24.0)
                    .step_by(0.5)
                    .show_value(false),
            );
        });
        if (size - app.settings.prefs.editor_font_size).abs() > f32::EPSILON {
            app.settings.prefs.editor_font_size = size;
            theme::set_mono_size(size);
        }
        note(
            ui,
            "Size of note text and the journal. Ctrl = makes it larger, Ctrl - makes it smaller, Ctrl 0 resets it to 13 pt.",
        );
        ui.add_space(6.0);

        // A live sample, drawn in the size the editor will use.
        let base = theme::mono_size();
        // Sample text sits on the page, no box around it.
        egui::Frame::none()
            .inner_margin(egui::Margin::symmetric(2.0, 4.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new("# Heading")
                        .font(theme::bold(base + 5.0))
                        .color(theme::text()),
                );
                ui.label(
                    RichText::new("The quick brown fox jumps over the lazy dog. 0123456789")
                        .font(egui::FontId::monospace(base))
                        .color(theme::text_dim()),
                );
            });

        ui.add_space(6.0);
        ui.checkbox(
            &mut app.settings.prefs.line_numbers,
            RichText::new("show line numbers").size(10.5),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("reset to 13 pt").clicked() {
                app.settings.prefs.editor_font_size = default_editor_font();
                theme::set_mono_size(default_editor_font());
            }
            if ui.button("reset text options").clicked() {
                app.settings.prefs.line_numbers = true;
                app.settings.prefs.editor_font_size = default_editor_font();
                theme::set_mono_size(default_editor_font());
            }
        });
    });

    if !app.mobile_layout {
        ui.add_space(6.0);
        ui_kit::group(ui, "interface", true, |ui| {
            let mut scale = app.settings.prefs.ui_scale;
            ui_kit::slider_row(
                ui,
                "interface scale",
                &format!("{:.0}%", scale * 100.0),
                |ui| {
                    ui.add(
                        egui::Slider::new(&mut scale, 0.8..=1.5)
                            .step_by(0.05)
                            .show_value(false),
                    );
                },
            );
            if (scale - app.settings.prefs.ui_scale).abs() > f32::EPSILON {
                app.settings.prefs.ui_scale = scale;
            }
            note(
                ui,
                "Scales the whole window: sidebar, icons, menus and text. Useful on a large or high-resolution screen.",
            );
            ui.add_space(4.0);
            if ui.button("reset scale to 100%").clicked() {
                app.settings.prefs.ui_scale = default_ui_scale();
            }
        });
    }

    ui.add_space(6.0);
    ui_kit::group(ui, "saving", true, |ui| {
        let delay = app.settings.prefs.autosave_ms;
        ui_kit::slider_row(ui, "autosave delay", &format!("{delay} ms"), |ui| {
            ui.add(
                egui::Slider::new(&mut app.settings.prefs.autosave_ms, 150..=3000)
                    .step_by(25.0)
                    .show_value(false),
            );
        });
        note(
            ui,
            "How long the editor waits after the last keystroke before writing the file. Ctrl S saves immediately.",
        );
    });

    ui.add_space(6.0);
    ui_kit::group(ui, "panels", true, |ui| {
        note(
            ui,
            "The assistant is closed at launch. Open it from the chat icon in the top bar whenever you want it.",
        );

        ui.add_space(8.0);
        ui_kit::section(ui, "file tree");
        note(
            ui,
            "Click a folder to fold it away, or use the arrows in the explorer header for the whole tree.",
        );
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            if ui.button("expand all").clicked() {
                app.explorer.expand_all();
            }
            if ui.button("collapse all").clicked() {
                app.explorer.collapse_all();
            }
        });
    });
}

fn assistant(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(
        ui,
        "Assistant",
        "A local Ollama model writes replies on this computer. Sampling and context are kept per model.",
    );
    app.chat.settings_page(ui);
}

fn sync(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(
        ui,
        "GitHub sync",
        "Commit this vault and push it to a repository you own.",
    );
    let Some(vault) = app.vault.clone() else {
        ui_kit::empty(ui, "Open a vault first — sync works per vault.");
        return;
    };
    app.sync.settings_page(ui, vault.root());
}

fn graph(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(
        ui,
        "Knowledge graph",
        "Every note is a node and every link between notes is an edge.",
    );

    match app.graph.stats() {
        Some((nodes, edges, dangling)) => {
            ui_kit::meta(
                ui,
                format!("{nodes} nodes · {edges} links · {dangling} links point at missing notes"),
            );
        }
        None => ui_kit::meta(ui, "not built yet — open the graph tab"),
    }

    ui.add_space(10.0);
    ui_kit::group(ui, "what to show", true, |ui| {
        let mut nodes = app.settings.prefs.graph_max_nodes;
        ui_kit::slider_row(ui, "node limit", &format!("{nodes}"), |ui| {
            ui.spacing_mut().slider_width = (ui.available_width() - 6.0).max(60.0);
            ui.add(
                egui::Slider::new(&mut nodes, 50..=1500)
                    .step_by(50.0)
                    .show_value(false),
            );
        });
        app.settings.prefs.graph_max_nodes = nodes;
        note(
            ui,
            "Above the limit the best connected notes are kept. A smaller limit draws faster on a big vault.",
        );

        ui.add_space(6.0);
        if ui
            .checkbox(
                &mut app.settings.prefs.graph_show_orphans,
                RichText::new("show notes with no links").size(10.5),
            )
            .changed()
        {
            app.graph.invalidate();
        }
        if ui
            .checkbox(
                &mut app.settings.prefs.graph_labels,
                RichText::new("label nodes").size(10.5),
            )
            .changed()
        {
            // Labels are drawn per frame, so nothing needs rebuilding.
        }
        ui.add_space(6.0);
        if ui.button("rebuild now").clicked() {
            app.graph.invalidate();
        }
    });

    ui.add_space(6.0);
    ui_kit::group(ui, "how links are found", false, |ui| {
        note(
            ui,
            "[[Note name]] or [[Note name|alias]] links a note by its file name.",
        );
        note(
            ui,
            "A markdown link to a .md file counts too: [text](Folder/Note.md).",
        );
        note(
            ui,
            "Links inside images, web addresses and anchors are ignored.",
        );
        note(
            ui,
            "The graph is built once on a worker thread and cached until a note changes.",
        );
    });

    ui.add_space(8.0);
    if ui.button("open the graph").clicked() {
        app.mode = Mode::Graph;
    }
}

fn about(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(ui, "About", "Shortcuts, and where everything is stored.");

    ui_kit::group(ui, "keyboard", true, |ui| {
        egui::Grid::new("settings-shortcuts")
            .num_columns(2)
            .spacing([18.0, 4.0])
            .show(ui, |ui| {
                for (keys, action) in [
                    ("Ctrl S", "save the open documents"),
                    ("Ctrl N", "new note"),
                    ("Ctrl J", "today's journal"),
                    ("Ctrl W", "close the active tab"),
                    ("Ctrl 1", "vault view"),
                    ("Ctrl 2", "calendar view"),
                    ("Ctrl ,", "this settings page"),
                    ("Ctrl =", "larger editor text"),
                    ("Ctrl -", "smaller editor text"),
                    ("Ctrl 0", "reset editor text to 13 pt"),
                    ("Enter", "send a chat message (Shift Enter: newline)"),
                ] {
                    ui.label(
                        RichText::new(keys)
                            .size(10.0)
                            .monospace()
                            .color(theme::text_dim()),
                    );
                    ui.label(RichText::new(action).size(10.0).color(theme::text_faint()));
                    ui.end_row();
                }
            });
    });

    ui.add_space(6.0);
    ui_kit::group(ui, "where data lives", true, |ui| {
        egui::Grid::new("settings-paths")
            .num_columns(2)
            .spacing([18.0, 4.0])
            .show(ui, |ui| {
                ui_kit::meta(ui, "vault");
                ui.label(
                    RichText::new(
                        app.vault
                            .as_ref()
                            .map(|vault| vault.root().display().to_string())
                            .unwrap_or_else(|| "—".to_string()),
                    )
                    .size(9.5)
                    .monospace()
                    .color(theme::text_faint()),
                );
                ui.end_row();
                ui_kit::meta(ui, "settings");
                ui.label(
                    RichText::new(path().display().to_string())
                        .size(9.5)
                        .monospace()
                        .color(theme::text_faint()),
                );
                ui.end_row();
                ui_kit::meta(ui, "github token");
                ui.label(
                    RichText::new("~/.config/delta/github.json (owner-only)")
                        .size(9.5)
                        .monospace()
                        .color(theme::text_faint()),
                );
                ui.end_row();
                ui_kit::meta(ui, "version");
                ui.label(
                    RichText::new(env!("CARGO_PKG_VERSION"))
                        .size(9.5)
                        .monospace()
                        .color(theme::text_faint()),
                );
                ui.end_row();
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_prefs_have_defaults_for_old_settings_files() {
        let prefs: AppSettings = serde_json::from_str(r#"{"autosave_ms":600}"#).unwrap();
        assert_eq!(prefs.editor_font_size, 13.0);
        assert_eq!(prefs.ui_scale, 1.0);
        assert!(prefs.line_numbers, "line numbers are on by default");
        assert_eq!(prefs.theme, theme::ThemeId::Zed, "Zed is the default theme");
    }

    #[test]
    fn editor_prefs_round_trip() {
        let prefs = AppSettings {
            editor_font_size: 17.5,
            ui_scale: 1.15,
            line_numbers: false,
            theme: theme::ThemeId::TokyoNight,
            ..Default::default()
        };
        let text = serde_json::to_string(&prefs).unwrap();
        assert_eq!(serde_json::from_str::<AppSettings>(&text).unwrap(), prefs);
    }
}

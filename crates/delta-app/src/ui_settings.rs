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
    /// Open the assistant panel when the app starts.
    #[serde(default = "default_true")]
    pub assistant_open: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            autosave_ms: default_autosave(),
            graph_max_nodes: default_graph_nodes(),
            graph_show_orphans: true,
            graph_labels: true,
            assistant_open: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Vault,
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
            Section::Editor => "saving and panels",
            Section::Assistant => "model, sampling, context",
            Section::Sync => "repository and token",
            Section::Graph => "nodes, links, labels",
            Section::About => "shortcuts and paths",
        }
    }
}

const SECTIONS: [Section; 6] = [
    Section::Vault,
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
    }
}

fn body(app: &mut VaultApp, ui: &mut egui::Ui) {
    match app.settings.section {
        Section::Vault => vault(app, ui),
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
                        theme::TEXT
                    } else {
                        theme::TEXT_DIM
                    });
                    let button = egui::Button::new(label)
                        .fill(if selected {
                            theme::BG_ACTIVE
                        } else {
                            theme::BG_CARD
                        })
                        .stroke(egui::Stroke::new(
                            1.0,
                            if selected {
                                theme::ACCENT
                            } else {
                                theme::LINE_SOFT
                            },
                        ))
                        .rounding(egui::Rounding::ZERO);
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
            .rect_filled(line, egui::Rounding::ZERO, theme::LINE_SOFT);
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
            .rect_filled(rect, egui::Rounding::ZERO, theme::BG_CARD);
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.top() + 4.0),
                egui::pos2(rect.left() + 2.0, rect.bottom() - 4.0),
            ),
            egui::Rounding::ZERO,
            theme::ACCENT,
        );
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, egui::Rounding::ZERO, theme::BG_PANEL);
    }
    let painter = ui.painter();
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.center().y - 5.0),
        egui::Align2::LEFT_CENTER,
        section.label(),
        egui::FontId::proportional(11.5),
        if selected {
            theme::TEXT
        } else {
            theme::TEXT_DIM
        },
    );
    painter.text(
        egui::pos2(rect.left() + 10.0, rect.center().y + 7.0),
        egui::Align2::LEFT_CENTER,
        section.hint(),
        egui::FontId::proportional(9.0),
        theme::TEXT_FAINT,
    );
    if response.clicked() {
        app.settings.section = section;
    }
}

fn heading(ui: &mut egui::Ui, title: &str, description: &str) {
    ui_kit::title(ui, title, 15.0);
    ui.add_space(1.0);
    ui.label(RichText::new(description).size(10.5).color(theme::TEXT_DIM));
    ui.add_space(8.0);
    ui_kit::hairline(ui);
    ui.add_space(10.0);
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(9.5).color(theme::TEXT_FAINT));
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

    egui::Frame::none()
        .fill(theme::BG_PANEL)
        .stroke(egui::Stroke::new(1.0, theme::LINE_SOFT))
        .inner_margin(egui::Margin::symmetric(12.0, 10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Grid::new("settings-vault")
                .num_columns(2)
                .spacing([16.0, 5.0])
                .show(ui, |ui| {
                    ui_kit::meta(ui, "name");
                    ui.label(RichText::new(vault.name()).size(11.5).color(theme::TEXT));
                    ui.end_row();
                    ui_kit::meta(ui, "folder");
                    ui.label(
                        RichText::new(vault.root().display().to_string())
                            .size(10.0)
                            .monospace()
                            .color(theme::TEXT_DIM),
                    );
                    ui.end_row();
                    ui_kit::meta(ui, "notes");
                    ui.label(
                        RichText::new(notes.to_string())
                            .size(10.5)
                            .color(theme::TEXT_DIM),
                    );
                    ui.end_row();
                    ui_kit::meta(ui, "journal days");
                    ui.label(
                        RichText::new(journals.to_string())
                            .size(10.5)
                            .color(theme::TEXT_DIM),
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
            if ui.button("use ./vault").clicked() {
                app.open_vault(crate::app::default_vault_path());
            }
            if ui.button("browse…").clicked() {
                app.show_vault_panel = true;
            }
        });
        if let Some(err) = &app.startup_error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(10.0).color(theme::DANGER));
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
                            .color(theme::TEXT_DIM),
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

fn editor(app: &mut VaultApp, ui: &mut egui::Ui) {
    heading(
        ui,
        "Editor & files",
        "How quickly work is written to disk, and which panels are open.",
    );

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
        let mut open = app.settings.prefs.assistant_open;
        if ui
            .checkbox(
                &mut open,
                RichText::new("open the assistant on launch").size(10.5),
            )
            .changed()
        {
            app.settings.prefs.assistant_open = open;
        }
        note(
            ui,
            "The assistant panel itself toggles from the chat icon in the top bar.",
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
                    ("Enter", "send a chat message (Shift Enter: newline)"),
                ] {
                    ui.label(
                        RichText::new(keys)
                            .size(10.0)
                            .monospace()
                            .color(theme::TEXT_DIM),
                    );
                    ui.label(RichText::new(action).size(10.0).color(theme::TEXT_FAINT));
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
                    .color(theme::TEXT_FAINT),
                );
                ui.end_row();
                ui_kit::meta(ui, "settings");
                ui.label(
                    RichText::new(path().display().to_string())
                        .size(9.5)
                        .monospace()
                        .color(theme::TEXT_FAINT),
                );
                ui.end_row();
                ui_kit::meta(ui, "github token");
                ui.label(
                    RichText::new("~/.config/delta/github.json (owner-only)")
                        .size(9.5)
                        .monospace()
                        .color(theme::TEXT_FAINT),
                );
                ui.end_row();
                ui_kit::meta(ui, "version");
                ui.label(
                    RichText::new(env!("CARGO_PKG_VERSION"))
                        .size(9.5)
                        .monospace()
                        .color(theme::TEXT_FAINT),
                );
                ui.end_row();
            });
    });
}

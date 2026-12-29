//! Sidebar: a real file tree for notes plus a grouped journal tree.
//!
//! Notes are created inside the selected folder (or the root); folders can be
//! nested to any depth. Expansion state lives here and is keyed by the stable
//! keys produced by `delta_core::explorer`.

use crate::app::Status;
use crate::ui_docs::{DocRef, DocsState};
use crate::{theme, ui_kit};
use chrono::Local;
use egui::text::LayoutJob;
use egui::{
    Align, Align2, Color32, FontId, Layout, Rect, RichText, Rounding, Sense, Stroke, TextFormat, Vec2,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use delta_core::explorer::{self, TreeKind};
use delta_core::{notes, SearchHit, Vault};

pub enum NoteMutation {
    Renamed { from: PathBuf, to: PathBuf },
    Deleted(PathBuf),
    FolderRenamed { from: PathBuf, to: PathBuf },
    FolderDeleted(PathBuf),
}

#[derive(Default)]
pub struct ExplorerOutcome {
    pub open: Option<DocRef>,
    pub mutation: Option<NoteMutation>,
    pub tree_changed: bool,
}

pub struct ExplorerState {
    pub tree: Vec<explorer::TreeEntry>,
    pub filter: String,
    pub hits: Vec<SearchHit>,
    pub renaming: Option<(PathBuf, String)>,
    renaming_folder: Option<(PathBuf, String)>,
    pub confirm_delete: Option<PathBuf>,
    pub error: Option<String>,
    expanded: HashSet<String>,
    new_folder: Option<(PathBuf, String)>,
    confirm_folder_delete: Option<PathBuf>,
    loaded: bool,
    last_filter: String,
}

impl ExplorerState {
    pub fn new() -> Self {
        Self {
            tree: Vec::new(),
            filter: String::new(),
            hits: Vec::new(),
            renaming: None,
            renaming_folder: None,
            confirm_delete: None,
            error: None,
            expanded: HashSet::new(),
            new_folder: None,
            confirm_folder_delete: None,
            loaded: false,
            last_filter: String::new(),
        }
    }

    pub fn refresh(&mut self, vault: &Vault) {
        match explorer::tree(vault) {
            Ok(tree) => {
                // Only the first load opens folders; a deliberate collapse-all
                // must survive the refresh that follows a create or rename.
                if !self.loaded {
                    for key in explorer::default_expanded(&tree) {
                        self.expanded.insert(key);
                    }
                }
                self.tree = tree;
                self.loaded = true;
                self.error = None;
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    pub fn ensure(&mut self, vault: &Vault) {
        if !self.loaded {
            self.refresh(vault);
        }
    }

    /// Open every folder in the tree.
    pub fn expand_all(&mut self) {
        self.expanded = self
            .tree
            .iter()
            .filter(|entry| entry.is_folder())
            .map(|entry| entry.key.clone())
            .collect();
    }

    /// Fold the whole tree back to its two roots.
    pub fn collapse_all(&mut self) {
        self.expanded.clear();
    }

    fn folder_rel(key: &str) -> Option<PathBuf> {
        key.strip_prefix("notes/").map(PathBuf::from)
    }

    fn node_visible(&self, entry: &explorer::TreeEntry, stack: &[(usize, String)]) -> bool {
        if entry.depth == 0 {
            return true;
        }
        let Some((parent_depth, parent_key)) = stack.iter().rev().find(|(d, _)| *d < entry.depth)
        else {
            return true;
        };
        if *parent_depth + 1 != entry.depth {
            return true;
        }
        self.expanded.contains(parent_key)
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        vault: &Vault,
        docs: &DocsState,
        status: &mut Status,
    ) -> ExplorerOutcome {
        let mut outcome = ExplorerOutcome::default();

        let filter_id = egui::Id::new("explorer-filter");
        ui.horizontal(|ui| {
            ui_kit::section(ui, "vault");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui_kit::icon_button(ui, ui_kit::Icon::Search, "search the whole vault")
                    .clicked()
                {
                    ui.memory_mut(|memory| memory.request_focus(filter_id));
                }
                if ui_kit::icon_button(ui, ui_kit::Icon::FolderPlus, "new folder in notes")
                    .clicked()
                {
                    self.new_folder = Some((PathBuf::new(), String::new()));
                }
                if ui_kit::icon_button(ui, ui_kit::Icon::Plus, "new note in notes").clicked() {
                    self.create_note(vault, Path::new(""), status, &mut outcome);
                }
                if ui_kit::icon_button(ui, ui_kit::Icon::ChevronUp, "collapse all folders")
                    .clicked()
                {
                    self.collapse_all();
                }
                if ui_kit::icon_button(ui, ui_kit::Icon::ChevronDown, "expand all folders")
                    .clicked()
                {
                    self.expand_all();
                }
            });
        });

        ui.add_space(4.0);
        // Search is borderless, with a hairline that turns accent on focus.
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .id(filter_id)
                .frame(false)
                .hint_text("search the whole vault…")
                .desired_width(f32::INFINITY),
        );
        let underline = egui::Rect::from_min_max(
            egui::pos2(search.rect.left(), search.rect.bottom()),
            egui::pos2(search.rect.right(), search.rect.bottom() + 1.0),
        );
        ui.painter().rect_filled(
            underline,
            Rounding::ZERO,
            if search.has_focus() {
                theme::accent()
            } else {
                theme::line_soft()
            },
        );
        if search.changed() {
            self.last_filter.clear();
        }
        ui.add_space(6.0);

        if self.last_filter != self.filter {
            self.last_filter = self.filter.clone();
            self.hits = if self.filter.trim().is_empty() {
                Vec::new()
            } else {
                notes::search_notes(vault, &self.filter, 20).unwrap_or_default()
            };
        }

        let query = self.filter.trim().to_lowercase();
        let highlight = self.filter.trim().to_string();
        let active = docs.active_doc().cloned();
        let mut open: Option<DocRef> = None;
        let mut rename: Option<(PathBuf, String)> = None;
        let mut delete: Option<PathBuf> = None;
        let mut rename_folder: Option<(PathBuf, String)> = None;
        let mut delete_folder: Option<PathBuf> = None;
        let mut new_note_at: Option<PathBuf> = None;
        let mut new_folder_at: Option<PathBuf> = None;

        egui::ScrollArea::vertical()
            .id_salt("explorer-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if !query.is_empty() {
                    let mut shown = false;
                    for entry in &self.tree {
                        match &entry.kind {
                            TreeKind::Note(path) => {
                                let title = path
                                    .file_stem()
                                    .map(|s| s.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                if !title.to_lowercase().contains(&query) {
                                    continue;
                                }
                                shown = true;
                                let doc = DocRef::Note(path.clone());
                                let (row, _) = tree_row(
                                    ui,
                                    ui_kit::Icon::Note,
                                    &title,
                                    None,
                                    active.as_ref() == Some(&doc),
                                    0,
                                    None,
                                    &highlight,
                                    &[],
                                );
                                if row.clicked() {
                                    open = Some(doc);
                                }
                            }
                            TreeKind::Journal(date) => {
                                let label = date.format("%a %d %b %Y").to_string();
                                if !label.to_lowercase().contains(&query) {
                                    continue;
                                }
                                shown = true;
                                let doc = DocRef::Journal(*date);
                                let (row, _) = tree_row(
                                    ui,
                                    ui_kit::Icon::Calendar,
                                    &label,
                                    None,
                                    active.as_ref() == Some(&doc),
                                    0,
                                    None,
                                    &highlight,
                                    &[],
                                );
                                if row.clicked() {
                                    open = Some(doc);
                                }
                            }
                            TreeKind::Folder => {}
                        }
                    }

                    // Words inside notes are listed even when a file name also
                    // matches, so a search shows where the text is used.
                    if !self.hits.is_empty() {
                        if shown {
                            ui.add_space(8.0);
                        }
                        ui_kit::section(ui, "in note text");
                        ui.add_space(2.0);
                        for hit in &self.hits {
                            let row = hit_row(ui, &hit.title, &hit.snippet, &highlight);
                            if row.clicked() {
                                open = Some(DocRef::Note(hit.rel.clone()));
                            }
                        }
                    } else if !shown {
                        ui_kit::empty(ui, "nothing matches");
                    }
                    return;
                }

                let mut stack: Vec<(usize, String)> = Vec::new();
                let mut create_notes: Vec<PathBuf> = Vec::new();
                let today = Local::now().date_naive();
                for entry in &self.tree {
                    while stack.last().is_some_and(|(d, _)| *d >= entry.depth) {
                        stack.pop();
                    }
                    if !self.node_visible(entry, &stack) {
                        continue;
                    }
                    match &entry.kind {
                        TreeKind::Folder => {
                            let is_notes = entry.key == "notes";
                            let is_journal = entry.key == "journal";
                            let expanded = self.expanded.contains(&entry.key);
                            let rel = Self::folder_rel(&entry.key).unwrap_or_default();
                            let icon = if is_journal {
                                ui_kit::Icon::Calendar
                            } else {
                                ui_kit::Icon::Folder
                            };
                            let actions: Vec<(ui_kit::Icon, &str)> =
                                if is_notes || entry.key.starts_with("notes/") {
                                    let mut list = vec![
                                        (ui_kit::Icon::Plus, "new note here"),
                                        (ui_kit::Icon::FolderPlus, "new subfolder"),
                                    ];
                                    if !is_notes {
                                        list.push((ui_kit::Icon::Close, "delete folder"));
                                    }
                                    list
                                } else {
                                    Vec::new()
                                };
                            let trailing = (entry.count > 0).then(|| entry.count.to_string());
                            let (row, clicked) = tree_row(
                                ui,
                                icon,
                                &entry.label,
                                trailing,
                                false,
                                entry.depth,
                                Some(expanded),
                                "",
                                &actions,
                            );
                            for (index, (action, _)) in actions.iter().enumerate() {
                                if !clicked.get(index).copied().unwrap_or(false) {
                                    continue;
                                }
                                match action {
                                    ui_kit::Icon::Plus => create_notes.push(rel.clone()),
                                    ui_kit::Icon::FolderPlus => {
                                        self.new_folder = Some((rel.clone(), String::new()))
                                    }
                                    ui_kit::Icon::Close => {
                                        self.confirm_folder_delete = Some(rel.clone())
                                    }
                                    _ => {}
                                }
                            }
                            // Right-click works like a file manager: creating
                            // is in the menu, not only on the hover buttons.
                            if is_notes || entry.key.starts_with("notes/") {
                                let name = rel
                                    .file_name()
                                    .map(|name| name.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                row.context_menu(|ui| {
                                    if ui.button("new note here").clicked() {
                                        new_note_at = Some(rel.clone());
                                        ui.close_menu();
                                    }
                                    if ui.button("new folder here").clicked() {
                                        new_folder_at = Some(rel.clone());
                                        ui.close_menu();
                                    }
                                    if !is_notes {
                                        ui.separator();
                                        if ui.button("rename…").clicked() {
                                            rename_folder = Some((rel.clone(), name.clone()));
                                            ui.close_menu();
                                        }
                                        if ui.button("delete…").clicked() {
                                            delete_folder = Some(rel.clone());
                                            ui.close_menu();
                                        }
                                    }
                                });
                            }
                            if row.clicked() && !clicked.iter().any(|hit| *hit) {
                                if expanded {
                                    self.expanded.remove(&entry.key);
                                } else {
                                    self.expanded.insert(entry.key.clone());
                                }
                            }
                            stack.push((entry.depth, entry.key.clone()));
                        }
                        TreeKind::Note(path) => {
                            let doc = DocRef::Note(path.clone());
                            let selected = active.as_ref() == Some(&doc);
                            let (row, _) = tree_row(
                                ui,
                                ui_kit::Icon::Note,
                                &entry.label,
                                None,
                                selected,
                                entry.depth,
                                None,
                                "",
                                &[],
                            );
                            if row.clicked() {
                                open = Some(doc);
                            }
                            let path = path.clone();
                            row.context_menu(|ui| {
                                if ui.button("rename…").clicked() {
                                    let title = path
                                        .file_stem()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                    rename = Some((path.clone(), title));
                                    ui.close_menu();
                                }
                                if ui.button("delete…").clicked() {
                                    delete = Some(path.clone());
                                    ui.close_menu();
                                }
                            });
                        }
                        TreeKind::Journal(date) => {
                            let doc = DocRef::Journal(*date);
                            let selected = active.as_ref() == Some(&doc);
                            let label = date.format("%a %d").to_string();
                            let trailing = (*date == today).then(|| "today".to_string());
                            let (row, _) = tree_row(
                                ui,
                                ui_kit::Icon::Calendar,
                                &label,
                                trailing,
                                selected,
                                entry.depth,
                                None,
                                "",
                                &[],
                            );
                            if row.clicked() {
                                open = Some(doc);
                            }
                        }
                    }
                }
                for folder in create_notes {
                    self.create_note(vault, &folder, status, &mut outcome);
                }
                if let Some(folder) = new_note_at {
                    self.create_note(vault, &folder, status, &mut outcome);
                }
            });

        if let Some(doc) = open {
            outcome.open = Some(doc);
        }
        if let Some(pair) = rename {
            self.renaming = Some(pair);
        }
        if let Some(path) = delete {
            self.confirm_delete = Some(path);
        }
        if let Some(pair) = rename_folder {
            self.renaming_folder = Some(pair);
        }
        if let Some(rel) = delete_folder {
            self.confirm_folder_delete = Some(rel);
        }
        if let Some(rel) = new_folder_at {
            self.new_folder = Some((rel, String::new()));
        }

        self.windows(ui, vault, status, &mut outcome);
        outcome
    }

    fn create_note(
        &mut self,
        vault: &Vault,
        folder: &Path,
        status: &mut Status,
        outcome: &mut ExplorerOutcome,
    ) {
        match notes::create_note_in(vault, folder, "Untitled", "# Untitled\n\n") {
            Ok(path) => {
                outcome.open = Some(DocRef::Note(path.clone()));
                outcome.tree_changed = true;
                let _ = path;
                status.ok("Note created");
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    fn windows(
        &mut self,
        ui: &egui::Ui,
        vault: &Vault,
        status: &mut Status,
        outcome: &mut ExplorerOutcome,
    ) {
        self.rename_window(ui, vault, outcome);
        self.rename_folder_window(ui, vault, outcome);
        self.delete_window(ui, vault, outcome);
        self.new_folder_window(ui, vault, status, outcome);
        self.delete_folder_window(ui, vault, status, outcome);
    }

    fn rename_window(&mut self, ui: &egui::Ui, vault: &Vault, outcome: &mut ExplorerOutcome) {
        let Some((from, current)) = self.renaming.clone() else {
            return;
        };

        let mut window_open = true;
        let mut apply = false;
        let mut name = current;

        egui::Window::new("Rename note")
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .default_width(320.0)
            .show(ui.ctx(), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .desired_width(f32::INFINITY)
                        .hint_text("note name"),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Rename").clicked() {
                        apply = true;
                    }
                });
            });

        if apply {
            let target = from
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(format!("{}.md", notes::sanitise_title(&name)));
            match notes::rename_note(vault, &from, &target) {
                Ok(to) => {
                    self.renaming = None;
                    outcome.mutation = Some(NoteMutation::Renamed { from, to });
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        } else if window_open {
            self.renaming = Some((from, name));
        } else {
            self.renaming = None;
        }
    }

    /// Keep the expansion state attached to a folder that changed its name.
    fn remap_expanded(&mut self, from: &Path, to: &Path) {
        let old_prefix = format!("notes/{}", from.to_string_lossy());
        let new_prefix = format!("notes/{}", to.to_string_lossy());
        self.expanded = self
            .expanded
            .iter()
            .map(|key| match key.strip_prefix(&old_prefix) {
                Some(rest) if rest.is_empty() => new_prefix.clone(),
                Some(rest) if rest.starts_with('/') => format!("{new_prefix}{rest}"),
                _ => key.clone(),
            })
            .collect();
        self.expanded.insert(new_prefix);
    }

    fn rename_folder_window(
        &mut self,
        ui: &egui::Ui,
        vault: &Vault,
        outcome: &mut ExplorerOutcome,
    ) {
        let Some((from, current)) = self.renaming_folder.clone() else {
            return;
        };

        let mut window_open = true;
        let mut apply = false;
        let mut name = current;

        egui::Window::new("Rename folder")
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .default_width(320.0)
            .show(ui.ctx(), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .desired_width(f32::INFINITY)
                        .hint_text("folder name"),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Rename").clicked() {
                        apply = true;
                    }
                });
            });

        if apply && !name.trim().is_empty() {
            let target = from
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(notes::sanitise_title(&name));
            match notes::rename_folder(vault, &from, &target) {
                Ok(to) => {
                    self.remap_expanded(&from, &to);
                    self.renaming_folder = None;
                    outcome.mutation = Some(NoteMutation::FolderRenamed { from, to });
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        } else if window_open {
            self.renaming_folder = Some((from, name));
        } else {
            self.renaming_folder = None;
        }
    }

    fn delete_window(&mut self, ui: &egui::Ui, vault: &Vault, outcome: &mut ExplorerOutcome) {
        let Some(path) = self.confirm_delete.clone() else {
            return;
        };

        let mut window_open = true;
        let mut apply = false;

        egui::Window::new("Delete note")
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .default_width(320.0)
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new(format!("Delete {}?", path.display()))
                        .size(12.0)
                        .color(theme::text()),
                );
                ui.label(
                    RichText::new("The file is removed from the vault.")
                        .size(10.0)
                        .color(theme::text_faint()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        apply = true;
                    }
                });
            });

        if apply {
            match notes::delete_note(vault, &path) {
                Ok(()) => {
                    self.confirm_delete = None;
                    outcome.mutation = Some(NoteMutation::Deleted(path));
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        } else if !window_open {
            self.confirm_delete = None;
        }
    }

    fn new_folder_window(
        &mut self,
        ui: &egui::Ui,
        vault: &Vault,
        status: &mut Status,
        outcome: &mut ExplorerOutcome,
    ) {
        let Some((parent, current)) = self.new_folder.clone() else {
            return;
        };

        let mut window_open = true;
        let mut apply = false;
        let mut name = current;

        egui::Window::new("New folder")
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .default_width(320.0)
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new("Folder name")
                        .size(10.5)
                        .color(theme::text_dim()),
                );
                let entry = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .desired_width(f32::INFINITY)
                        .hint_text("folder name"),
                );
                // Enter creates, the window's X closes.
                if entry.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
                ui.add_space(6.0);
                if ui.button("Create").clicked() {
                    apply = true;
                }
            });

        if apply && !name.trim().is_empty() {
            match notes::create_folder_in(vault, &parent, &name) {
                Ok(rel) => {
                    self.expanded.insert(parent.to_string_lossy().to_string());
                    self.expanded.insert(format!("notes/{}", rel.display()));
                    self.new_folder = None;
                    outcome.tree_changed = true;
                    status.ok("Folder created");
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        } else if window_open {
            self.new_folder = Some((parent, name));
        } else {
            self.new_folder = None;
        }
    }

    fn delete_folder_window(
        &mut self,
        ui: &egui::Ui,
        vault: &Vault,
        status: &mut Status,
        outcome: &mut ExplorerOutcome,
    ) {
        let Some(rel) = self.confirm_folder_delete.clone() else {
            return;
        };

        let mut window_open = true;
        let mut apply = false;

        egui::Window::new("Delete folder")
            .collapsible(false)
            .resizable(false)
            .open(&mut window_open)
            .default_width(340.0)
            .show(ui.ctx(), |ui| {
                ui.label(
                    RichText::new(format!(
                        "Delete folder {} and all its notes?",
                        rel.display()
                    ))
                    .size(12.0)
                    .color(theme::text()),
                );
                ui.label(
                    RichText::new("Everything inside is removed from the vault.")
                        .size(10.0)
                        .color(theme::text_faint()),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Delete").clicked() {
                        apply = true;
                    }
                });
            });

        if apply {
            match notes::delete_folder(vault, &rel) {
                Ok(()) => {
                    self.confirm_folder_delete = None;
                    outcome.mutation = Some(NoteMutation::FolderDeleted(rel));
                    status.ok("Folder deleted");
                }
                Err(err) => self.error = Some(err.to_string()),
            }
        } else if !window_open {
            self.confirm_folder_delete = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renaming_a_folder_keeps_its_expansion() {
        let mut state = ExplorerState::new();
        state.expanded.insert("notes/a".to_string());
        state.expanded.insert("notes/a/b".to_string());
        state.expanded.insert("notes/aardvark".to_string());
        state.expanded.insert("notes/other".to_string());

        state.remap_expanded(Path::new("a"), Path::new("z"));

        assert!(state.expanded.contains("notes/z"), "the folder stays open");
        assert!(state.expanded.contains("notes/z/b"), "children follow too");
        assert!(!state.expanded.contains("notes/a"));
        assert!(
            state.expanded.contains("notes/aardvark"),
            "a prefix that only looks similar is left alone"
        );
        assert!(state.expanded.contains("notes/other"));
    }

    #[test]
    fn a_click_on_a_hover_button_is_routed_to_that_button() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 120.0));
        let row = std::cell::Cell::new(Rect::ZERO);

        let run = |events: Vec<egui::Event>| -> Vec<bool> {
            let mut input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            input.events = events;
            let mut flags = Vec::new();
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (response, clicked) = tree_row(
                        ui,
                        ui_kit::Icon::Folder,
                        "notes",
                        Some("3".to_string()),
                        false,
                        0,
                        Some(true),
                        "",
                        &[
                            (ui_kit::Icon::Plus, "new note here"),
                            (ui_kit::Icon::FolderPlus, "new folder here"),
                        ],
                    );
                    row.set(response.rect);
                    flags = clicked;
                });
            });
            flags
        };

        // First frame lays the row out; the buttons appear while hovering.
        let _ = run(Vec::new());
        let hit = egui::pos2(row.get().right() - 17.0, row.get().center().y);

        let press = |pos: egui::Pos2| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ]
        };

        assert_eq!(
            run(press(hit)),
            vec![true, false],
            "a press on the first button is the button's, not the row's"
        );

        let name = egui::pos2(row.get().left() + 40.0, row.get().center().y);
        assert_eq!(
            run(press(name)),
            vec![false, false],
            "a press on the name belongs to the row"
        );
    }

    #[test]
    fn search_matches_are_found_case_insensitively() {
        assert_eq!(matches_in("Meeting notes", "meet"), vec![0..4]);
        assert_eq!(matches_in("a-b a-b", "a"), vec![0..1, 4..5]);
        assert_eq!(matches_in("Notes", "note"), vec![0..4]);
        assert!(matches_in("Meeting", "xyz").is_empty());
        assert!(matches_in("Meeting", "   ").is_empty());
    }

    #[test]
    fn the_highlight_keeps_every_character_and_marks_the_word() {
        let job = highlight_job(
            "Pasted image here",
            "image",
            FontId::proportional(11.5),
            Color32::WHITE,
        );

        assert_eq!(job.text, "Pasted image here", "nothing is dropped");
        let marked = job
            .sections
            .iter()
            .find(|section| section.format.background != Color32::TRANSPARENT)
            .expect("the match is its own coloured section");
        assert_eq!(&job.text[marked.byte_range.clone()], "image");
        assert_eq!(marked.format.color, theme::accent());
    }
}

/// One row of the file tree: optional chevron, icon, name, dim count and
/// hover-only actions. Returns the row response plus one flag per action,
/// in the order the actions were passed.
#[allow(clippy::too_many_arguments)]
fn tree_row(
    ui: &mut egui::Ui,
    icon: ui_kit::Icon,
    label: &str,
    trailing: Option<String>,
    selected: bool,
    depth: usize,
    chevron: Option<bool>,
    highlight: &str,
    actions: &[(ui_kit::Icon, &'static str)],
) -> (egui::Response, Vec<bool>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 24.0), Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();

    if selected {
        painter.rect_filled(rect, theme::radius_surface(), theme::bg_selected());
        painter.rect_filled(
            Rect::from_min_max(
                egui::pos2(rect.left(), rect.top() + 2.0),
                egui::pos2(rect.left() + 2.0, rect.bottom() - 2.0),
            ),
            Rounding::ZERO,
            theme::accent(),
        );
    } else if hovered {
        painter.rect_filled(rect, theme::radius_surface(), theme::bg_hover());
    }

    // Quiet indent guides keep nested notes readable without heavy borders.
    for level in 1..depth {
        let x = rect.left() + 10.0 + level as f32 * 13.0 - 6.5;
        painter.line_segment(
            [
                egui::pos2(x, rect.top() + 4.0),
                egui::pos2(x, rect.bottom() - 4.0),
            ],
            Stroke::new(1.0, theme::line_soft()),
        );
    }

    let mut x = rect.left() + 7.0 + depth as f32 * 13.0;
    if let Some(expanded) = chevron {
        let c = egui::pos2(x + 4.0, rect.center().y);
        let stroke = Stroke::new(1.2, theme::text_faint());
        if expanded {
            painter.line_segment(
                [egui::pos2(c.x - 3.0, c.y - 1.5), egui::pos2(c.x, c.y + 1.5)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x, c.y + 1.5), egui::pos2(c.x + 3.0, c.y - 1.5)],
                stroke,
            );
        } else {
            painter.line_segment(
                [egui::pos2(c.x - 1.5, c.y - 3.0), egui::pos2(c.x + 1.5, c.y)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x + 1.5, c.y), egui::pos2(c.x - 1.5, c.y + 3.0)],
                stroke,
            );
        }
        x += 12.0;
    }

    let icon_color = if selected {
        theme::accent()
    } else if hovered {
        theme::text_dim()
    } else {
        theme::text_faint()
    };
    ui_kit::draw_icon(
        painter,
        Rect::from_center_size(egui::pos2(x + 7.0, rect.center().y), egui::vec2(14.0, 14.0)),
        icon,
        icon_color,
    );
    x += 20.0;

    let mut clicked = vec![false; actions.len()];
    let mut reserved = 0.0;
    let actions_shown = hovered && !actions.is_empty();
    let mut action_rects: Vec<Rect> = Vec::new();
    if actions_shown {
        let pointer = ui.input(|input| input.pointer.hover_pos());
        let mut right = rect.right() - 8.0;
        for (action, tip) in actions.iter() {
            let action_rect = Rect::from_center_size(
                egui::pos2(right - 9.0, rect.center().y),
                Vec2::new(18.0, 18.0),
            );
            let over = pointer.is_some_and(|point| action_rect.contains(point));
            if over {
                ui.painter()
                    .rect_filled(action_rect, theme::radius_surface(), theme::bg_hover());
            }
            ui_kit::draw_icon(
                ui.painter(),
                action_rect,
                *action,
                if over { theme::text() } else { theme::text_dim() },
            );
            if over {
                response.clone().on_hover_text(*tip);
            }
            action_rects.push(action_rect);
            right -= 20.0;
            reserved += 20.0;
        }
    }

    // The row is one clickable surface, so a press on a button is routed by
    // position. Separate button widgets would fight the row for the pointer and
    // drop the click.
    if response.clicked() {
        if let Some(point) = ui.input(|input| input.pointer.interact_pos()) {
            if let Some(index) = action_rects.iter().position(|rect| rect.contains(point)) {
                clicked[index] = true;
            }
        }
    }

    if let Some(trailing) = trailing {
        if !trailing.is_empty() {
            // The count sits left of the hover buttons, never under them.
            let trailing_x = rect.right() - 8.0 - reserved - 6.0;
            reserved += trailing.chars().count() as f32 * 5.6 + 8.0;
            painter.text(
                egui::pos2(trailing_x, rect.center().y),
                Align2::RIGHT_CENTER,
                trailing,
                FontId::monospace(9.0),
                theme::text_faint(),
            );
        }
    }

    let label_right = (rect.right() - 6.0 - reserved).max(x + 10.0);
    let label_color = if selected {
        theme::text()
    } else {
        theme::text_dim()
    };
    let galley = ui.fonts(|fonts| {
        fonts.layout_job(highlight_job(
            label,
            highlight,
            FontId::proportional(11.5),
            label_color,
        ))
    });
    painter
        .with_clip_rect(Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(label_right, rect.bottom()),
        ))
        .galley(
            egui::pos2(x, rect.center().y - galley.size().y / 2.0),
            galley,
            label_color,
        );

    (response, clicked)
}

/// Byte ranges of `query` inside `text`, case-insensitively.
fn matches_in(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let lowered = text.to_lowercase();
    if lowered.len() != text.len() {
        // Folding changed the byte length, so offsets would not line up.
        return Vec::new();
    }
    lowered
        .match_indices(&query.to_lowercase())
        .map(|(start, found)| start..start + found.len())
        .collect()
}

/// Lay out `text` with every occurrence of `query` picked out in the accent
/// colour, so search results are scannable rather than just listed.
fn highlight_job(text: &str, query: &str, font: FontId, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut cursor = 0usize;
    for range in matches_in(text, query) {
        if range.start > cursor {
            job.append(
                &text[cursor..range.start],
                0.0,
                TextFormat::simple(font.clone(), color),
            );
        }
        let mut marked = TextFormat::simple(font.clone(), theme::accent());
        marked.background = theme::accent().gamma_multiply(0.16);
        job.append(&text[range.clone()], 0.0, marked);
        cursor = range.end;
    }
    if cursor < text.len() {
        job.append(&text[cursor..], 0.0, TextFormat::simple(font, color));
    }
    job
}

/// A full-text search hit: the note's name with the query highlighted, and the
/// matching line underneath with the same highlight.
fn hit_row(ui: &mut egui::Ui, title: &str, snippet: &str, query: &str) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 34.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius_surface(), theme::bg_hover());
    }

    let left = rect.left() + 8.0;
    let flat = snippet.trim().replace('\n', " ");
    let title_galley = ui.fonts(|fonts| {
        fonts.layout_job(highlight_job(
            title,
            query,
            FontId::proportional(11.5),
            theme::text_dim(),
        ))
    });
    let snippet_galley = ui.fonts(|fonts| {
        fonts.layout_job(highlight_job(
            &flat,
            query,
            FontId::proportional(9.5),
            theme::text_faint(),
        ))
    });

    let painter = ui.painter().with_clip_rect(Rect::from_min_max(
        egui::pos2(left, rect.top()),
        egui::pos2(rect.right() - 6.0, rect.bottom()),
    ));
    painter.galley(
        egui::pos2(left, rect.top() + 4.0),
        title_galley,
        theme::text_dim(),
    );
    painter.galley(
        egui::pos2(left, rect.top() + 18.0),
        snippet_galley,
        theme::text_faint(),
    );

    response
}

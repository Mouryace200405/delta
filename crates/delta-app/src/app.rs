use crate::ui_docs::{DocRef, DocsState};
use crate::ui_explorer::{ExplorerOutcome, ExplorerState, NoteMutation};
use crate::{
    logo, theme, ui_calendar, ui_chat, ui_graph, ui_kanban, ui_kit, ui_mobile, ui_settings,
    ui_sync,
};
use egui::{Align, Layout, RichText, Rounding, Stroke};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Instant;
use delta_core::vault::CONFIG_FILE;
use delta_core::{notes, Vault};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Vault,
    Graph,
    Kanban,
    Calendar,
    Settings,
}

impl Mode {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Mode::Vault => "Vault",
            Mode::Graph => "Graph",
            Mode::Kanban => "Kanban",
            Mode::Calendar => "Calendar",
            Mode::Settings => "Settings",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Ok,
    Warn,
    Err,
}

impl Tone {
    pub(crate) fn color(self) -> egui::Color32 {
        match self {
            Tone::Ok => theme::OK,
            Tone::Warn => theme::WARN,
            Tone::Err => theme::DANGER,
        }
    }
}

pub struct Status {
    pub text: String,
    pub tone: Tone,
    pub at: Instant,
}

impl Status {
    pub fn new() -> Self {
        Self {
            text: "Ready".to_string(),
            tone: Tone::Ok,
            at: Instant::now(),
        }
    }

    pub fn ok(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.tone = Tone::Ok;
        self.at = Instant::now();
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.tone = Tone::Warn;
        self.at = Instant::now();
    }

    pub fn err(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.tone = Tone::Err;
        self.at = Instant::now();
    }
}

pub struct VaultApp {
    pub vault: Option<Vault>,
    pub mode: Mode,
    pub docs: DocsState,
    pub explorer: ExplorerState,
    pub calendar: ui_calendar::CalendarState,
    pub chat: ui_chat::ChatState,
    pub sync: ui_sync::SyncState,
    pub graph: ui_graph::GraphState,
    pub kanban: ui_kanban::KanbanState,
    pub settings: ui_settings::SettingsState,
    pub status: Status,
    /// The phone shell's own state; unused on the desktop.
    pub mobile: ui_mobile::MobileState,
    /// True when this build draws the phone shell, so pages that have a phone
    /// form (settings) know which one to use.
    pub mobile_layout: bool,
    pub recents: Vec<PathBuf>,
    pub vault_input: String,
    pub show_vault_panel: bool,
    pub show_sidebar: bool,
    pub startup_error: Option<String>,
    /// Resident memory of this process, refreshed for the status bar.
    pub memory_mb: Option<u64>,
    memory_at: Option<Instant>,
    /// When the phone shell last measured the window insets, in egui seconds.
    insets_at: f64,
}

impl VaultApp {
    /// `vault` pins the folder to open; the desktop leaves it `None` and gets
    /// the recent list, while the Android build points at its private data.
    pub fn new_at(_cc: &eframe::CreationContext<'_>, vault: Option<PathBuf>) -> Self {
        Self::new_bare(vault)
    }

    /// The app without eframe's creation context. It carries nothing the app
    /// uses, so tests can build the whole window and draw it headlessly.
    pub(crate) fn new_bare(vault: Option<PathBuf>) -> Self {
        let recents = load_recents();
        let target = vault
            .or_else(|| recents.first().cloned())
            .unwrap_or_else(default_vault_path);
        let settings = ui_settings::SettingsState::new();

        let mut docs = DocsState::new();
        docs.autosave_ms = settings.prefs.autosave_ms;
        let mut chat = ui_chat::ChatState::new();
        chat.open = settings.prefs.assistant_open;

        let mut app = Self {
            vault: None,
            mode: Mode::Vault,
            docs,
            explorer: ExplorerState::new(),
            calendar: ui_calendar::CalendarState::empty(),
            chat,
            sync: ui_sync::SyncState::new(),
            graph: ui_graph::GraphState::new(),
            kanban: ui_kanban::KanbanState::new(chrono::Local::now().date_naive()),
            settings,
            status: Status::new(),
            mobile: ui_mobile::MobileState::default(),
            mobile_layout: ui_mobile::active(),
            vault_input: target.display().to_string(),
            recents,
            show_vault_panel: false,
            show_sidebar: true,
            startup_error: None,
            memory_mb: None,
            memory_at: None,
            insets_at: 0.0,
        };
        app.open_vault(target);
        app
    }

    pub(crate) fn open_vault(&mut self, path: PathBuf) {
        if let Some(old) = self.vault.clone() {
            let _ = self.docs.save_all(&old);
        }

        let existed = path.join(CONFIG_FILE).exists();
        match Vault::open(&path) {
            Ok(vault) => {
                let seeded = if existed {
                    false
                } else {
                    match delta_core::demo::seed(&vault) {
                        Ok(()) => true,
                        Err(err) => {
                            self.status
                                .warn(format!("Vault created, demo seed failed: {err}"));
                            false
                        }
                    }
                };

                let today = chrono::Local::now().date_naive();
                self.docs = DocsState::new();
                self.explorer = ExplorerState::new();
                self.explorer.ensure(&vault);
                self.calendar = ui_calendar::CalendarState::new(&vault, today);
                self.docs.open_journal(&vault, today);

                self.vault_input = path.display().to_string();
                self.vault = Some(vault);
                self.sync.opened(&path);
                self.graph = ui_graph::GraphState::new();
                self.kanban = ui_kanban::KanbanState::new(today);
                self.recents.retain(|known| known != &path);
                self.recents.insert(0, path.clone());
                self.recents.truncate(6);
                save_recents(&self.recents);
                self.show_vault_panel = false;
                self.startup_error = None;
                self.mode = Mode::Vault;

                if seeded {
                    self.status
                        .ok("New vault created — demo notes, a day and events.");
                } else {
                    self.status.ok(format!("Vault open — {}", path.display()));
                }
            }
            Err(err) => {
                self.startup_error = Some(err.to_string());
                self.status.err(format!("Could not open vault: {err}"));
            }
        }
    }

    pub(crate) fn open_doc(&mut self, vault: &Vault, doc: DocRef) {
        // With a split open, a file opened from the tree or a link goes to the
        // right pane; the left pane keeps what it was showing.
        let result = if self.docs.split {
            self.docs.open_in_split(vault, doc)
        } else {
            self.docs.open(vault, doc)
        };
        if let Err(err) = result {
            self.status.err(err);
            return;
        }
        self.mode = Mode::Vault;
    }

    pub(crate) fn apply_explorer(&mut self, outcome: ExplorerOutcome, vault: &Vault) {
        if let Some(doc) = outcome.open {
            self.open_doc(vault, doc);
        }

        let had_mutation = outcome.mutation.is_some();
        if let Some(mutation) = outcome.mutation {
            match mutation {
                NoteMutation::Renamed { from, to } => {
                    // The note's title is its file name, so the leading heading
                    // follows the rename too.
                    let title = to
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.docs.rekey_note(&from, &to);
                    if let Some(doc) = self.docs.notes.get_mut(&to) {
                        if notes::set_heading_title(&mut doc.buf, &title) {
                            doc.mark_dirty();
                        }
                    } else if let Ok(mut text) = notes::read_note(vault, &to) {
                        if notes::set_heading_title(&mut text, &title) {
                            let _ = notes::write_note(vault, &to, &text);
                        }
                    }
                    self.status.ok("Note renamed");
                }
                NoteMutation::Deleted(path) => {
                    self.docs.close_note(&path);
                    self.status.ok("Note deleted");
                }
                NoteMutation::FolderRenamed { from, to } => {
                    let paths: Vec<PathBuf> = self
                        .docs
                        .note_paths()
                        .filter(|path| path.starts_with(&from))
                        .cloned()
                        .collect();
                    for path in paths {
                        if let Ok(rest) = path.strip_prefix(&from) {
                            self.docs.rekey_note(&path, &to.join(rest));
                        }
                    }
                    self.status.ok("Folder renamed");
                }
                NoteMutation::FolderDeleted(folder) => {
                    let paths: Vec<PathBuf> = self
                        .docs
                        .note_paths()
                        .filter(|p| p.starts_with(&folder))
                        .cloned()
                        .collect();
                    for path in paths {
                        self.docs.close_note(&path);
                    }
                    self.status.ok("Folder deleted");
                }
            }
            self.explorer.refresh(vault);
        }

        if outcome.tree_changed {
            self.explorer.refresh(vault);
        }

        if had_mutation {
            self.sync.note_write();
            self.graph.invalidate();
        }
    }

    pub(crate) fn switch_mode(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        if let Some(vault) = self.vault.clone() {
            let report = self.docs.save_all(&vault);
            if report.journal_written {
                self.calendar.chips_dirty = true;
            }
            if mode == Mode::Calendar {
                self.calendar.reload_events(&vault);
                self.calendar.chips_dirty = true;
            }
            if mode == Mode::Kanban {
                // The board follows the journal day that is already open.
                if let Some(DocRef::Journal(date)) = self.docs.active_doc().cloned() {
                    self.kanban = ui_kanban::KanbanState::new(date);
                }
            }
            self.explorer.refresh(&vault);
        }
        self.mode = mode;
    }

    fn autosave(&mut self, ctx: &egui::Context, vault: &Vault) {
        let report = self.docs.autosave(ctx, vault);

        if report.journal_written {
            self.calendar.chips_dirty = true;
            self.explorer.refresh(vault);
        }

        if report.total() > 0 {
            self.sync.note_write();
            self.graph.invalidate();
            self.status.ok(match (report.notes, report.journals) {
                (0, journals) => format!("saved {journals} journal day(s)"),
                (notes, 0) => format!("saved {notes} note(s)"),
                (notes, journals) => format!("saved {notes} note(s) · {journals} day(s)"),
            });
        }

        for err in report.errors {
            self.status.err(err);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (
            save,
            vault_mode,
            calendar_mode,
            close_tab,
            new_note,
            today,
            settings_mode,
            toggle_sidebar,
        ) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num1),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Num2),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::W),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::N),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::J),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::B),
            )
        });

        if toggle_sidebar {
            self.show_sidebar = !self.show_sidebar;
        }

        if vault_mode {
            self.switch_mode(Mode::Vault);
        }
        if calendar_mode {
            self.switch_mode(Mode::Calendar);
        }
        if settings_mode {
            self.switch_mode(Mode::Settings);
        }

        let Some(vault) = self.vault.clone() else {
            return;
        };

        if save {
            let report = self.docs.save_all(&vault);
            if report.journal_written {
                self.calendar.chips_dirty = true;
                self.explorer.refresh(&vault);
            }
            match report.errors.first() {
                Some(err) => self.status.err(err.clone()),
                None if report.total() == 0 => self.status.ok("Nothing to save"),
                None => self.status.ok("Saved"),
            }
        }

        if close_tab {
            let had = self.docs.active.is_some();
            self.docs.close_active(&vault);
            if had {
                self.calendar.chips_dirty = true;
                self.status.ok("Tab closed");
            }
        }

        if new_note {
            match notes::create_note(&vault, "Untitled", "# Untitled\n\n") {
                Ok(path) => {
                    self.explorer.refresh(&vault);
                    self.open_doc(&vault, DocRef::Note(path));
                    self.status.ok("Note created");
                }
                Err(err) => self.status.err(err.to_string()),
            }
        }

        if today {
            self.docs
                .open_journal(&vault, chrono::Local::now().date_naive());
            self.mode = Mode::Vault;
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar")
            .exact_height(36.0)
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let sidebar_tint = if self.show_sidebar {
                        theme::TEXT_DIM
                    } else {
                        theme::ACCENT
                    };
                    if ui_kit::icon_button_tinted(
                        ui,
                        ui_kit::Icon::Panel,
                        "show/hide the file tree (Ctrl B)",
                        sidebar_tint,
                        theme::TEXT,
                    )
                    .clicked()
                    {
                        self.show_sidebar = !self.show_sidebar;
                    }
                    ui.add_space(10.0);

                    for mode in [Mode::Vault, Mode::Calendar] {
                        self.mode_button(ui, mode);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // The graph and the kanban live on the trailing side.
                        self.mode_button(ui, Mode::Graph);
                        self.mode_button(ui, Mode::Kanban);
                        ui.add_space(10.0);
                        if ui_kit::icon_button(ui, ui_kit::Icon::Home, "open another vault")
                            .clicked()
                        {
                            self.show_vault_panel = true;
                        }
                        self.sync.top_bar_button(ui);
                        let tint = if self.chat.open {
                            theme::ACCENT
                        } else {
                            theme::TEXT_FAINT
                        };
                        if ui_kit::icon_button_tinted(
                            ui,
                            ui_kit::Icon::Chat,
                            "assistant chat (Ollama)",
                            tint,
                            theme::TEXT,
                        )
                        .clicked()
                        {
                            self.chat.open = !self.chat.open;
                        }
                        let settings_tint = if self.mode == Mode::Settings {
                            theme::ACCENT
                        } else {
                            theme::TEXT_FAINT
                        };
                        if ui_kit::icon_button_tinted(
                            ui,
                            ui_kit::Icon::Settings,
                            "settings — vault, editor, assistant, sync and graph",
                            settings_tint,
                            theme::TEXT,
                        )
                        .clicked()
                        {
                            let target = if self.mode == Mode::Settings {
                                Mode::Vault
                            } else {
                                Mode::Settings
                            };
                            self.switch_mode(target);
                        }
                        ui_kit::shortcut(ui, "Ctrl S  Ctrl W  Ctrl N  Ctrl J  Ctrl ,");
                    });
                });
            });
    }

    /// One mode tab, with the accent underline when it is the current mode.
    fn mode_button(&mut self, ui: &mut egui::Ui, mode: Mode) {
        let selected = self.mode == mode;
        let label = mode.label().to_lowercase();
        let response = ui_kit::text_button(ui, &label, selected);
        if response.clicked() {
            self.switch_mode(mode);
        }
        if selected {
            let rect = response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(rect.left(), rect.bottom() + 1.0),
                    egui::pos2(rect.right(), rect.bottom() + 2.0),
                ),
                Rounding::ZERO,
                theme::ACCENT,
            );
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context, vault: &Vault) {
        if self.mode == Mode::Settings || !self.show_sidebar {
            return;
        }
        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(248.0)
            .width_range(200.0..=400.0)
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0, theme::LINE_SOFT))
                    .inner_margin(egui::Margin::symmetric(9.0, 9.0)),
            )
            .show(ctx, |ui| match self.mode {
                Mode::Vault | Mode::Graph | Mode::Kanban => {
                    self.explorer.ensure(vault);
                    let outcome = self.explorer.show(ui, vault, &self.docs, &mut self.status);
                    self.apply_explorer(outcome, vault);
                    if let Some(err) = self.explorer.error.clone() {
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).size(9.5).color(theme::DANGER));
                    }
                }
                Mode::Calendar => ui_calendar::sidebar(ui, &mut self.calendar),
                Mode::Settings => {}
            });
    }

    /// Keep a cheap read on this process's resident memory (twice a second).
    fn refresh_memory(&mut self) {
        if self
            .memory_at
            .is_some_and(|at| at.elapsed().as_millis() < 750)
        {
            return;
        }
        self.memory_mb = rss_mb();
        self.memory_at = Some(Instant::now());
    }

    fn status_bar(&mut self, ctx: &egui::Context, vault: &Vault) {
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(22.0)
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 3.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui_kit::status_dot(ui, self.status.tone.color());
                    ui_kit::meta(ui, self.status.text.clone());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(mb) = self.memory_mb {
                            ui_kit::meta(ui, format!("{mb} MB"));
                        }
                        ui_kit::meta(ui, vault.root().display().to_string());
                        ui_kit::meta(ui, format!("{} tab(s)", self.docs.tabs.len()));
                        if let Some(doc) = self.docs.active_doc() {
                            let (title, _) = self.docs.tab_title(doc);
                            ui_kit::meta(ui, title);
                        }
                    });
                });
            });
    }

    fn chat_panel(&mut self, ctx: &egui::Context) {
        if !self.chat.open || self.mode == Mode::Settings {
            return;
        }
        egui::SidePanel::right("assistant_panel")
            .resizable(true)
            .default_width(330.0)
            .width_range(280.0..=560.0)
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0, theme::LINE_SOFT))
                    .inner_margin(egui::Margin::symmetric(10.0, 9.0)),
            )
            .show(ctx, |ui| self.chat.panel(ui));
    }

    fn central(&mut self, ctx: &egui::Context, vault: &Vault) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_APP)
                    .inner_margin(egui::Margin::symmetric(14.0, 12.0)),
            )
            .show(ctx, |ui| match self.mode {
                Mode::Vault => {
                    let action = self.docs.show(ui, vault);
                    if action.open_calendar {
                        self.switch_mode(Mode::Calendar);
                    }
                    if action.tree_changed {
                        self.explorer.refresh(vault);
                    }
                }
                Mode::Graph => {
                    if let Some(path) = self.graph.show(ui, vault, &self.settings.prefs) {
                        match self.docs.open_note(vault, path) {
                            Ok(()) => {
                                self.mode = Mode::Vault;
                                self.status.ok("Opened from the graph");
                            }
                            Err(err) => self.status.err(err),
                        }
                    }
                }
                Mode::Kanban => ui_kanban::show(ui, vault, &mut self.docs, &mut self.kanban),
                Mode::Settings => ui_settings::page(self, ui),
                Mode::Calendar => {
                    if let Some(date) =
                        ui_calendar::show(ui, vault, &mut self.calendar, &mut self.status)
                    {
                        self.docs.open_journal(vault, date);
                        self.mode = Mode::Vault;
                    }
                }
            });
    }

    fn vault_window(&mut self, ctx: &egui::Context) {
        if !self.show_vault_panel {
            return;
        }

        let mut open = self.show_vault_panel;
        egui::Window::new("Vault")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(430.0)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "A vault is a folder: notes/ holds markdown, journal/ holds one file per day you wrote.",
                    )
                    .size(10.5)
                    .color(theme::TEXT_DIM),
                );
                ui.add_space(8.0);
                ui.label(RichText::new("folder path").size(9.5).color(theme::TEXT_FAINT));
                ui.add(
                    egui::TextEdit::singleline(&mut self.vault_input)
                        .desired_width(f32::INFINITY)
                        .hint_text("/home/you/Vault"),
                );
                ui.horizontal(|ui| {
                    if ui.button("Open vault").clicked() {
                        let path = PathBuf::from(self.vault_input.trim());
                        if path.as_os_str().is_empty() {
                            self.status.err("Enter a folder path first.");
                        } else {
                            self.open_vault(path);
                        }
                    }
                    if ui.button("Use ./vault").clicked() {
                        self.open_vault(default_vault_path());
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(4.0);
                ui.label(RichText::new("recent").size(9.5).color(theme::TEXT_FAINT));

                let recents = self.recents.clone();
                for path in recents {
                    if ui
                        .selectable_label(false, RichText::new(path.display().to_string()).size(11.0))
                        .clicked()
                    {
                        self.open_vault(path);
                    }
                }

                if let Some(err) = &self.startup_error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(err).size(10.5).color(theme::DANGER));
                }
            });
        self.show_vault_panel = open;
    }

    pub(crate) fn no_vault_ui(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::BG_APP))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(120.0);
                    let (mark, _) =
                        ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::hover());
                    logo::draw(ui.painter(), mark, theme::ACCENT, theme::BG_APP);
                    ui.add_space(8.0);
                    ui.label(RichText::new("Delta").size(22.0).color(theme::TEXT));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("No vault is open.")
                            .size(11.0)
                            .color(theme::TEXT_DIM),
                    );
                    if let Some(err) = &self.startup_error {
                        ui.add_space(6.0);
                        ui.label(RichText::new(err).size(10.5).color(theme::DANGER));
                    }
                    ui.add_space(12.0);
                    if ui.button("Open a vault…").clicked() {
                        self.show_vault_panel = true;
                    }
                });
            });
    }
}

impl eframe::App for VaultApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ctx);
        self.refresh_memory();

        // The phone keyboard opens and closes without a resize, so the insets
        // are measured again on a slow beat: the page then stops above the
        // keyboard and the caret stays in view.
        if crate::ui_mobile::active() {
            let now = ctx.input(|input| input.time);
            if now - self.insets_at > 0.15 {
                self.insets_at = now;
                crate::poll_insets();
            }
            // While a field has the caret the keyboard may be opening, and
            // while the keyboard is open it may be closing: keep waking up to
            // measure it. Without this the app sleeps on a stale keyboard
            // height and the page keeps a band of empty space at the bottom.
            if ctx.memory(|memory| memory.focused()).is_some()
                || crate::ui_mobile::keyboard() > 0.0
            {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
        }

        #[cfg(not(target_os = "android"))]
        {
            if let Some(notice) = crate::tts::take_notice() {
                if notice.error {
                    self.status.err(notice.text);
                } else {
                    self.status.ok(notice.text);
                }
            }
            // The read-aloud button and its tooltip follow the worker.
            if crate::tts::speaking() {
                ctx.request_repaint_after(std::time::Duration::from_millis(400));
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            if let Some(vault) = self.vault.clone() {
                let _ = self.docs.save_all(&vault);
            }
        }

        match self.vault.clone() {
            Some(vault) => {
                self.autosave(ctx, &vault);
                self.sync.poll(ctx, vault.root());
                if ui_mobile::active() {
                    // A phone has one column: the drawer, the nav bar and the
                    // safe areas replace the sidebar, status bar and chat panel.
                    ui_mobile::update(self, ctx, &vault);
                } else {
                    self.top_bar(ctx);
                    self.sidebar(ctx, &vault);
                    self.status_bar(ctx, &vault);
                    self.chat_panel(ctx);
                    self.central(ctx, &vault);
                }
                self.vault_window(ctx);
                self.sync.window(ctx, vault.root());
            }
            None => {
                self.no_vault_ui(ctx);
                self.vault_window(ctx);
            }
        }
    }
}

/// This process's resident memory in MiB, straight from `/proc/self/status`.
fn rss_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024);
        }
    }
    None
}

pub(crate) fn default_vault_path() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("vault")
}

#[derive(Serialize, Deserialize, Default)]
struct PersistedState {
    recents: Vec<String>,
}

/// `~/.config/delta`: app state and preferences, shared by every vault.
pub(crate) fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("delta")
}

fn state_path() -> PathBuf {
    config_dir().join("state.json")
}

fn load_recents() -> Vec<PathBuf> {
    let path = state_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(state) = serde_json::from_str::<PersistedState>(&text) else {
        return Vec::new();
    };
    state.recents.into_iter().map(PathBuf::from).collect()
}

fn save_recents(recents: &[PathBuf]) {
    let path = state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let state = PersistedState {
        recents: recents
            .iter()
            .map(|path| path.display().to_string())
            .collect(),
    };
    if let Ok(text) = serde_json::to_string_pretty(&state) {
        let _ = std::fs::write(path, text);
    }
}

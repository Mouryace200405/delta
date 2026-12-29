//! Open documents: a flat tab strip, one editor area, per-document autosave.

use crate::{theme, ui_journal, ui_kit, ui_notes};
use chrono::{Local, NaiveDate};
use egui::{Align, Layout, RichText, Rounding};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;
use delta_core::{JournalSave, Vault};

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum DocRef {
    Note(PathBuf),
    Journal(NaiveDate),
}

#[derive(Default)]
pub struct SaveReport {
    pub notes: usize,
    pub journals: usize,
    pub journal_written: bool,
    pub errors: Vec<String>,
}

impl SaveReport {
    pub fn total(&self) -> usize {
        self.notes + self.journals
    }
}

pub struct DocsAction {
    pub open_calendar: bool,
    pub tree_changed: bool,
}

pub struct DocsState {
    pub tabs: Vec<DocRef>,
    pub active: Option<usize>,
    pub notes: HashMap<PathBuf, ui_notes::NoteDoc>,
    pub journals: BTreeMap<NaiveDate, ui_journal::JournalDoc>,
    pub error: Option<String>,
    /// The split view: the active document, shown a second time beside it.
    pub split: bool,
    /// What the right pane shows; `None` mirrors the active document.
    pub split_doc: Option<DocRef>,
    /// Where the divider sits, as a share of the available width.
    pub split_fraction: f32,
    /// How long an edit sits before it is written, set on the settings page.
    pub autosave_ms: u64,
    /// Phone layout: no split control, and tabs with room for a fingertip.
    pub compact: bool,
}

impl DocsState {
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            notes: HashMap::new(),
            journals: BTreeMap::new(),
            error: None,
            split: false,
            split_doc: None,
            split_fraction: 0.5,
            autosave_ms: 600,
            compact: false,
        }
    }

    pub fn active_doc(&self) -> Option<&DocRef> {
        self.active.and_then(|index| self.tabs.get(index))
    }

    pub fn open_note(&mut self, vault: &Vault, path: PathBuf) -> Result<(), String> {
        let reference = DocRef::Note(path.clone());
        if let Some(index) = self.tabs.iter().position(|tab| tab == &reference) {
            self.active = Some(index);
            return Ok(());
        }
        let note = ui_notes::NoteDoc::load(vault, path.clone())?;
        self.notes.insert(path.clone(), note);
        self.tabs.push(reference);
        self.active = Some(self.tabs.len() - 1);
        Ok(())
    }

    pub fn open_journal(&mut self, vault: &Vault, date: NaiveDate) {
        let reference = DocRef::Journal(date);
        if let Some(index) = self.tabs.iter().position(|tab| tab == &reference) {
            self.active = Some(index);
            return;
        }
        let doc = ui_journal::JournalDoc::load(vault, date);
        self.journals.insert(date, doc);
        self.tabs.push(reference);
        self.active = Some(self.tabs.len() - 1);
    }

    /// Open a document in the right pane of the split, leaving the left pane on
    /// the document it already shows. The file becomes a tab so it is saved and
    /// closed like any other.
    pub fn open_in_split(&mut self, vault: &Vault, doc: DocRef) -> Result<(), String> {
        if !self.split {
            return self.open(vault, doc);
        }
        let previous = self.active;
        if let Err(err) = self.open(vault, doc.clone()) {
            self.active = previous;
            return Err(err);
        }
        self.active = previous;
        // Asking for the left pane's own file just mirrors it again.
        self.split_doc = if self.active_doc() == Some(&doc) {
            None
        } else {
            Some(doc)
        };
        Ok(())
    }

    pub fn open(&mut self, vault: &Vault, doc: DocRef) -> Result<(), String> {
        match doc {
            DocRef::Note(path) => self.open_note(vault, path),
            DocRef::Journal(date) => {
                self.open_journal(vault, date);
                Ok(())
            }
        }
    }

    pub fn close(&mut self, index: usize, vault: &Vault) {
        if index >= self.tabs.len() {
            return;
        }
        let doc = self.tabs.remove(index);
        if self.split_doc.as_ref() == Some(&doc) {
            self.split_doc = None;
        }
        match doc {
            DocRef::Note(path) => {
                if let Some(mut note) = self.notes.remove(&path) {
                    let _ = note.save(vault, &path);
                }
            }
            DocRef::Journal(date) => {
                if let Some(mut day) = self.journals.remove(&date) {
                    let _ = day.save(vault);
                }
            }
        }
        self.fix_active(index);
    }

    pub fn close_active(&mut self, vault: &Vault) {
        if let Some(index) = self.active {
            self.close(index, vault);
        }
    }

    pub fn note_paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.notes.keys()
    }

    pub fn close_note(&mut self, path: &Path) {
        if matches!(self.split_doc.as_ref(), Some(DocRef::Note(p)) if p == path) {
            self.split_doc = None;
        }
        self.notes.remove(path);
        if let Some(index) = self
            .tabs
            .iter()
            .position(|doc| matches!(doc, DocRef::Note(p) if p == path))
        {
            self.tabs.remove(index);
            self.fix_active(index);
        }
    }

    pub fn rekey_note(&mut self, from: &Path, to: &Path) {
        if let Some(mut doc) = self.notes.remove(from) {
            doc.path = to.to_path_buf();
            self.notes.insert(to.to_path_buf(), doc);
        }
        for doc in self.tabs.iter_mut() {
            if let DocRef::Note(path) = doc {
                if path == from {
                    *path = to.to_path_buf();
                }
            }
        }
    }

    fn fix_active(&mut self, removed: usize) {
        let Some(active) = self.active else {
            return;
        };
        if self.tabs.is_empty() {
            self.active = None;
        } else if removed < active {
            self.active = Some(active - 1);
        } else if removed == active {
            self.active = Some(active.min(self.tabs.len() - 1));
        }
    }

    /// Save everything that is dirty, right now.
    pub fn save_all(&mut self, vault: &Vault) -> SaveReport {
        let mut report = SaveReport::default();

        for (path, doc) in self.notes.iter_mut() {
            if !doc.is_dirty() {
                continue;
            }
            match doc.save(vault, path) {
                Ok(()) => report.notes += 1,
                Err(err) => report.errors.push(err),
            }
        }

        for doc in self.journals.values_mut() {
            if doc.dirty_since.is_none() {
                continue;
            }
            match doc.save(vault) {
                Ok(outcome) => {
                    report.journals += 1;
                    if written(&outcome) {
                        report.journal_written = true;
                    }
                }
                Err(err) => report.errors.push(err),
            }
        }

        report
    }

    /// Save documents whose debounce has passed, and keep repainting until then.
    pub fn autosave(&mut self, ctx: &egui::Context, vault: &Vault) -> SaveReport {
        let mut report = SaveReport::default();
        let mut pending = false;
        let delay = Duration::from_millis(self.autosave_ms);

        for (path, doc) in self.notes.iter_mut() {
            if !doc.is_dirty() {
                continue;
            }
            match doc.dirty_since {
                Some(at) if at.elapsed() >= delay => match doc.save(vault, path) {
                    Ok(()) => report.notes += 1,
                    Err(err) => report.errors.push(err),
                },
                Some(_) => pending = true,
                None => {}
            }
        }

        for doc in self.journals.values_mut() {
            match doc.dirty_since {
                Some(at) if at.elapsed() >= delay => match doc.save(vault) {
                    Ok(outcome) => {
                        report.journals += 1;
                        if written(&outcome) {
                            report.journal_written = true;
                        }
                    }
                    Err(err) => report.errors.push(err),
                },
                Some(_) => pending = true,
                None => {}
            }
        }

        if pending {
            ctx.request_repaint_after(Duration::from_millis(150));
        }

        report
    }

    pub fn tab_title(&self, doc: &DocRef) -> (String, bool) {
        match doc {
            DocRef::Note(path) => {
                let title = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Untitled".to_string());
                let dirty = self
                    .notes
                    .get(path)
                    .map(|note| note.is_dirty())
                    .unwrap_or(false);
                (title, dirty)
            }
            DocRef::Journal(date) => {
                let dirty = self
                    .journals
                    .get(date)
                    .map(|doc| doc.dirty_since.is_some())
                    .unwrap_or(false);
                let done = self
                    .journals
                    .get(date)
                    .map(|doc| doc.day.open_todo_count())
                    .unwrap_or(0);
                let title = if done > 0 {
                    format!("{} · {}", date.format("%d %b"), done)
                } else {
                    date.format("%d %b").to_string()
                };
                (title, dirty)
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, vault: &Vault) -> DocsAction {
        let mut action = DocsAction {
            open_calendar: false,
            tree_changed: false,
        };

        if self.tabs.is_empty() {
            self.empty_state(ui, vault);
            action.tree_changed = self.tabs.last().is_some();
            return action;
        }

        let titles: Vec<(String, bool)> = self.tabs.iter().map(|doc| self.tab_title(doc)).collect();
        let active = self.active;
        let compact = self.compact;
        let mut activate: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut split_clicked = false;

        // A phone has one document on screen and the title bar already names
        // it, so the tab strip would only cost a row of writing space.
        if !compact {
        egui::Frame::none()
            .fill(theme::bg_panel())
            .inner_margin(egui::Margin {
                left: 6.0,
                right: 6.0,
                top: 2.0,
                bottom: 0.0,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // A phone shows one pane, so there is nothing to split.
                        if !compact {
                            let tint = if self.split {
                                theme::accent()
                            } else {
                                theme::text_faint()
                            };
                            if ui_kit::icon_button_tinted(
                                ui,
                                ui_kit::Icon::Split,
                                "split: the same document twice",
                                tint,
                                theme::text(),
                            )
                            .clicked()
                            {
                                split_clicked = true;
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            egui::ScrollArea::horizontal()
                                .id_salt("tabs-scroll")
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 1.0;
                                        for (index, (title, dirty)) in titles.iter().enumerate() {
                                            let is_active = active == Some(index);
                                            let (clicked, closed) =
                                                tab(ui, title, *dirty, is_active, compact);
                                            if closed {
                                                close = Some(index);
                                            } else if clicked {
                                                activate = Some(index);
                                            }
                                        }
                                    });
                                });
                        });
                    });
                });
            });
        }

        ui_kit::hairline(ui);

        if split_clicked {
            self.toggle_split();
        }

        if let Some(index) = close {
            self.close(index, vault);
        }
        if let Some(index) = activate {
            if index < self.tabs.len() {
                self.active = Some(index);
            }
        }

        ui.add_space(8.0);

        let Some(index) = self.active else {
            return action;
        };
        if index >= self.tabs.len() {
            self.active = None;
            return action;
        }

        let doc = self.tabs[index].clone();
        if !self.split {
            action.open_calendar = self.pane(ui, vault, &doc, 0);
            return action;
        }
        // The right pane mirrors the active document until another file is
        // opened into it.
        let right = self.split_doc.clone().unwrap_or_else(|| doc.clone());

        // The same document twice, like a code editor's split: both panes read
        // and write one buffer, each keeping its own caret and scroll.
        let mut open_calendar = false;
        let full = ui.available_rect_before_wrap();
        let handle = 7.0;
        let usable = (full.width() - handle).max(260.0);
        let fraction = self.split_fraction.clamp(0.15, 0.85);
        let left_w = (usable * fraction).max(130.0);
        let right_w = (usable - left_w).max(130.0);
        let padding = egui::Margin::symmetric(4.0, 0.0);

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                egui::vec2(left_w, full.height()),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(left_w);
                    egui::Frame::none()
                        .inner_margin(padding)
                        .show(ui, |ui| {
                            open_calendar |= self.pane(ui, vault, &doc, 0);
                        });
                },
            );

            // The divider is the drag handle for the two panes.
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(handle, full.height()), egui::Sense::drag());
            let hot = response.hovered() || response.dragged();
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                egui::Rounding::ZERO,
                if hot { theme::bg_card() } else { theme::bg_app() },
            );
            painter.vline(
                rect.center().x,
                rect.y_range(),
                egui::Stroke::new(1.0, if hot { theme::accent() } else { theme::line_soft() }),
            );
            if hot {
                ui.ctx()
                    .set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if response.dragged() {
                let moved = left_w + response.drag_delta().x;
                self.split_fraction = (moved / usable).clamp(0.15, 0.85);
            }

            ui.allocate_ui_with_layout(
                egui::vec2(right_w, full.height()),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(right_w);
                    egui::Frame::none()
                        .inner_margin(padding)
                        .show(ui, |ui| {
                            open_calendar |= self.pane(ui, vault, &right, 1);
                        });
                },
            );
        });

        action.open_calendar = open_calendar;
        action
    }

    /// One document's editing surface; true when it asks for the calendar.
    fn pane(&mut self, ui: &mut egui::Ui, vault: &Vault, doc: &DocRef, side: usize) -> bool {
        let mut link: Option<String> = None;
        let out = ui
            .push_id(("document", doc, side), |ui| match doc {
                DocRef::Note(path) => match self.notes.get_mut(path) {
                    Some(note) => {
                        ui_notes::body(ui, vault, note, side, self.compact);
                        link = note.open_link.take();
                        false
                    }
                    None => {
                        ui_kit::empty(ui, "this note is no longer open");
                        false
                    }
                },
                DocRef::Journal(date) => match self.journals.get_mut(date) {
                    Some(day) => matches!(
                        ui_journal::body(ui, vault, day, self.compact),
                        ui_journal::JournalAction::OpenCalendar
                    ),
                    None => false,
                },
            })
            .inner;
        // A clicked `[[note]]` opens here, where the tabs are known.
        if let Some(target) = link {
            self.open_link(vault, &target);
        }
        out
    }

    /// Open what a `[[name]]` link points at; a name that no note has becomes a
    /// new note with that title, the way Obsidian creates it on click.
    fn open_link(&mut self, vault: &Vault, target: &str) {
        let name = target.trim();
        if name.is_empty() {
            return;
        }
        if let Some(path) = note_by_name(vault, name) {
            if let Err(err) = self.open_note(vault, path) {
                self.error = Some(err);
            }
            return;
        }
        match delta_core::notes::create_note(vault, name, &format!("# {name}\n\n")) {
            Ok(path) => {
                if let Err(err) = self.open_note(vault, path) {
                    self.error = Some(err);
                }
            }
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    /// Turn the two-pane view on or off; it opens mirroring the active document.
    fn toggle_split(&mut self) {
        self.split = !self.split && self.active_doc().is_some();
        self.split_doc = None;
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, vault: &Vault) {
        ui.vertical_centered(|ui| {
            ui.add_space(110.0);
            ui_kit::title(ui, "no document open", 14.0);
            ui.add_space(2.0);
            ui_kit::empty(ui, "pick a note or a journal day from the explorer");
            ui.add_space(10.0);
            if ui.button("today's journal").clicked() {
                self.open_journal(vault, Local::now().date_naive());
            }
            if ui.button("new note").clicked() {
                match delta_core::notes::create_note(vault, "Untitled", "# Untitled\n\n") {
                    Ok(path) => {
                        let _ = self.open_note(vault, path);
                    }
                    Err(err) => self.error = Some(err.to_string()),
                }
            }
        });
    }
}

/// A note by its file name: an exact match first, then any case.
fn note_by_name(vault: &Vault, name: &str) -> Option<PathBuf> {
    let entries = delta_core::notes::list_notes(vault).ok()?;
    let root = vault.notes_dir();
    let mut loose = None;
    for entry in entries.iter().filter(|entry| !entry.is_dir) {
        let stem = entry.name.strip_suffix(".md").unwrap_or(&entry.name);
        if stem == name {
            return Some(root.join(&entry.rel));
        }
        if stem.eq_ignore_ascii_case(name) && loose.is_none() {
            loose = Some(root.join(&entry.rel));
        }
    }
    loose
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_vault(tag: &str) -> Vault {
        let dir = std::env::temp_dir().join(format!("delta-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp vault");
        Vault::open(&dir).expect("vault")
    }

    fn frame_input() -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 800.0),
            )),
            ..Default::default()
        }
    }

    /// One frame of the document area; returns how many line numbers each half
    /// painted.
    fn render(docs: &mut DocsState, vault: &Vault, ctx: &egui::Context) -> [usize; 2] {
        let output = ctx.run(frame_input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = docs.show(ui, vault);
            });
        });
        let mut numbers = [0usize; 2];
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                if text.galley.job.text.trim().parse::<usize>().is_ok()
                    && clipped.clip_rect.contains(text.pos)
                {
                    numbers[if text.pos.x < 400.0 { 0 } else { 1 }] += 1;
                }
            }
        }
        numbers
    }

    #[test]
    fn splitting_shows_the_same_document_twice() {
        let vault = temp_vault("split");
        let note = delta_core::notes::create_note(&vault, "One", "# One\n\n").expect("note");

        let mut docs = DocsState::new();
        assert!(!docs.split);
        docs.toggle_split();
        assert!(!docs.split, "nothing to split without an open document");

        docs.open(&vault, DocRef::Note(note.clone())).expect("open");
        docs.toggle_split();
        assert!(docs.split, "the split opens");
        assert_eq!(docs.tabs, vec![DocRef::Note(note.clone())], "one tab only");
        assert_eq!(docs.split_fraction, 0.5, "the divider starts in the middle");

        docs.toggle_split();
        assert!(!docs.split, "a second press closes the split");
    }

    #[test]
    fn the_split_paints_line_numbers_in_both_halves() {
        let vault = temp_vault("split-gutters");
        let note = delta_core::notes::create_note(&vault, "Both", "# Both\n\nline two\nline three\n")
            .expect("note");

        let mut docs = DocsState::new();
        docs.open(&vault, DocRef::Note(note)).expect("open");
        docs.split = true;

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let _ = render(&mut docs, &vault, &ctx);
        let numbers = render(&mut docs, &vault, &ctx);

        assert!(
            numbers[0] > 0 && numbers[1] > 0,
            "both halves of the split paint their own line numbers, got {numbers:?}"
        );
        assert_eq!(docs.notes.len(), 1, "both panes read one document");
        assert_eq!(docs.tabs.len(), 1, "the split adds no tab");
    }

    #[test]
    fn a_blank_journal_day_is_numbered_in_both_halves() {
        let vault = temp_vault("split-blank");
        let day = chrono::Local::now().date_naive();

        let mut docs = DocsState::new();
        docs.open_journal(&vault, day);
        docs.split = true;

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let _ = render(&mut docs, &vault, &ctx);
        let numbers = render(&mut docs, &vault, &ctx);

        assert!(
            numbers[0] > 0 && numbers[1] > 0,
            "an empty day still numbers its first line in both halves, got {numbers:?}"
        );
    }

    #[test]
    fn another_file_can_be_opened_into_the_right_pane() {
        let vault = temp_vault("split-other");
        let one = delta_core::notes::create_note(&vault, "One", "# One\n\nfirst\n")
            .expect("note");
        let two = delta_core::notes::create_note(&vault, "Two", "# Two\n\nsecond\n")
            .expect("note");

        let mut docs = DocsState::new();
        docs.open(&vault, DocRef::Note(one.clone())).expect("open");
        docs.toggle_split();
        assert!(docs.split_doc.is_none(), "the split starts on the same file");

        docs.open_in_split(&vault, DocRef::Note(two.clone()))
            .expect("open into the split");
        assert_eq!(docs.active, Some(0), "the left pane keeps its document");
        assert_eq!(docs.split_doc, Some(DocRef::Note(two.clone())));
        assert_eq!(docs.tabs.len(), 2, "the other file becomes a tab");

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let _ = render(&mut docs, &vault, &ctx);
        let output = ctx.run(frame_input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = docs.show(ui, &vault);
            });
        });
        let mut left = false;
        let mut right = false;
        for clipped in &output.shapes {
            if let egui::Shape::Text(text) = &clipped.shape {
                if text.pos.y < 80.0 {
                    continue;
                }
                let body = &text.galley.job.text;
                if text.pos.x < 400.0 && body.contains("One") {
                    left = true;
                }
                if text.pos.x > 400.0 && body.contains("Two") {
                    right = true;
                }
            }
        }
        assert!(left && right, "the left pane keeps One and the right shows Two");

        // Asking for the left pane's own file returns to one document twice.
        docs.open_in_split(&vault, DocRef::Note(one)).expect("mirror");
        assert!(docs.split_doc.is_none());

        docs.open_in_split(&vault, DocRef::Note(two.clone()))
            .expect("open into the split");
        docs.close_note(&two);
        assert!(
            docs.split_doc.is_none(),
            "closing the right pane's file mirrors the left again"
        );
    }

    #[test]
    fn the_divider_can_be_dragged() {
        let vault = temp_vault("split-drag");
        let note = delta_core::notes::create_note(&vault, "Drag", "# Drag\n\nbody\n").expect("note");

        let mut docs = DocsState::new();
        docs.open(&vault, DocRef::Note(note)).expect("open");
        docs.split = true;

        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // Half of 900 minus the handle, plus its middle: the divider's centre.
        let divider = egui::pos2((900.0 - 7.0) * 0.5 + 3.5, 300.0);
        let press = egui::Event::PointerButton {
            pos: divider,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        };
        let drag_to = egui::pos2(divider.x + 120.0, 300.0);

        let mut run = |events: Vec<egui::Event>| {
            let mut input = frame_input();
            input.events = events;
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let _ = docs.show(ui, &vault);
                });
            });
        };
        run(Vec::new());
        run(vec![egui::Event::PointerMoved(divider), press]);
        run(vec![egui::Event::PointerMoved(drag_to)]);
        run(vec![egui::Event::PointerMoved(drag_to)]);

        assert!(
            docs.split_fraction > 0.55,
            "dragging the divider right widens the left pane, got {}",
            docs.split_fraction
        );
    }

}

fn written(outcome: &Option<JournalSave>) -> bool {
    matches!(
        outcome,
        Some(JournalSave::Written(_)) | Some(JournalSave::Removed(_))
    )
}

fn tab(
    ui: &mut egui::Ui,
    title: &str,
    dirty: bool,
    active: bool,
    compact: bool,
) -> (bool, bool) {
    let mut clicked = false;
    let mut closed = false;

    // A thumb needs a taller target than a mouse pointer does.
    let pad = if compact { 11.0 } else { 5.0 };

    // Flat tab: the active tab is a neutral ink step with one accent mark.
    let response = egui::Frame::none()
        .fill(if active {
            theme::bg_selected()
        } else {
            egui::Color32::TRANSPARENT
        })
        .rounding(theme::radius_surface())
        .inner_margin(egui::Margin::symmetric(10.0, pad))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let label = RichText::new(title).size(10.5).color(if active {
                    theme::text()
                } else {
                    theme::text_dim()
                });
                if ui.add(egui::Button::new(label).frame(false)).clicked() {
                    clicked = true;
                }
                if dirty {
                    ui_kit::status_dot(ui, theme::accent());
                }
                if ui_kit::remove_button(ui, "close tab").clicked() {
                    closed = true;
                }
            });
        })
        .response;

    if active {
        let rect = response.rect;
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.top()),
                egui::pos2(rect.right(), rect.top() + 1.0),
            ),
            Rounding::ZERO,
            theme::accent(),
        );
    }

    (clicked, closed)
}

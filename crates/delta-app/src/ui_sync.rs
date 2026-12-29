//! GitHub sync panel: repository state, the token, and background sync.
//!
//! Everything network- and disk-heavy runs on a worker thread, so typing in a
//! note never waits for a push. Auto-sync is debounced after an edit and also
//! runs on a timer, which is what keeps a vault that changes through the
//! calendar or a rename in step with GitHub.

use crate::sync;
use crate::{theme, ui_kit};
use egui::{RichText, Rounding};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub struct SyncState {
    pub open: bool,
    remote_input: String,
    token_input: String,
    /// The token last written to disk, so it is only rewritten when it changes.
    saved_token: String,
    pub auto: bool,
    status: sync::GitStatus,
    connecting: bool,
    busy: bool,
    notice: Option<(String, bool)>,
    work_rx: Option<Receiver<Result<String, String>>>,
    status_rx: Option<Receiver<(PathBuf, sync::GitStatus)>>,
    last_status: Option<Instant>,
    /// An edit happened; sync once it has been quiet for a moment.
    dirty_since: Option<Instant>,
    last_attempt: Option<Instant>,
    root: PathBuf,
}

impl SyncState {
    pub fn new() -> Self {
        let saved_token = sync::load_token().unwrap_or_default();
        let state = Self {
            open: false,
            remote_input: String::new(),
            token_input: saved_token.clone(),
            saved_token,
            auto: true,
            status: sync::GitStatus::default(),
            connecting: false,
            busy: false,
            notice: None,
            work_rx: None,
            status_rx: None,
            last_status: None,
            dirty_since: None,
            last_attempt: None,
            root: PathBuf::new(),
        };
        state
    }

    /// Reset for a newly opened vault and read its repository state.
    pub fn opened(&mut self, root: &Path) {
        self.root = root.to_path_buf();
        self.status = sync::GitStatus::default();
        self.remote_input.clear();
        self.notice = None;
        self.busy = false;
        self.connecting = false;
        self.work_rx = None;
        self.status_rx = None;
        self.last_status = None;
        self.dirty_since = None;
        self.last_attempt = None;
        self.request_status();
    }

    pub fn note_write(&mut self) {
        if !self.root.as_os_str().is_empty() {
            self.dirty_since = Some(Instant::now());
        }
    }

    /// Toolbar entry: a `sync` label that opens the panel, tinted by state.
    pub fn top_bar_button(&mut self, ui: &mut egui::Ui) {
        let (label, hover) = if self.busy {
            ("syncing…".to_string(), "a sync is running".to_string())
        } else if let Some((text, ok)) = &self.notice {
            let _ = ok;
            ("sync".to_string(), text.clone())
        } else if !self.status.connected() {
            (
                "sync".to_string(),
                "connect this vault to GitHub".to_string(),
            )
        } else if self.status.clean() {
            ("sync".to_string(), "everything is pushed".to_string())
        } else {
            (
                "sync •".to_string(),
                format!("{} file(s) not pushed yet", self.status.changed),
            )
        };
        let response = ui_kit::text_button(ui, &label, self.open);
        if response.clicked() {
            self.open = !self.open;
            self.request_status();
        }
        response.on_hover_text(hover);
    }

    pub fn poll(&mut self, ctx: &egui::Context, root: &Path) {
        if self.root != root {
            self.opened(root);
        }

        if let Some(rx) = self.status_rx.take() {
            match rx.try_recv() {
                Ok((_, status)) => {
                    self.status = status;
                    self.last_status = Some(Instant::now());
                    if self.remote_input.trim().is_empty() {
                        if let Some(remote) = &self.status.remote {
                            self.remote_input = remote.clone();
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.status_rx = Some(rx);
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                Err(TryRecvError::Disconnected) => {}
            }
        }

        if let Some(rx) = self.work_rx.take() {
            match rx.try_recv() {
                Ok(Ok(message)) => {
                    self.busy = false;
                    self.connecting = false;
                    self.notice = Some((message, true));
                    self.request_status();
                }
                Ok(Err(err)) => {
                    self.busy = false;
                    self.connecting = false;
                    self.notice = Some((err, false));
                    self.request_status();
                }
                Err(TryRecvError::Empty) => {
                    self.work_rx = Some(rx);
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                Err(TryRecvError::Disconnected) => {
                    self.busy = false;
                    self.connecting = false;
                }
            }
        }

        if self.auto
            && self.status.connected()
            && !self.busy
            && self.status_rx.is_none()
            && self
                .last_status
                .map_or(true, |at| at.elapsed() >= Duration::from_secs(20))
        {
            self.request_status();
        }

        self.maybe_auto();

        if self.busy || self.status_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(140));
        }
    }

    fn maybe_auto(&mut self) {
        if !self.auto || self.busy || !self.status.connected() {
            return;
        }
        // Never spam an HTTPS remote without a token: that is an auth error,
        // not a sync.
        let needs_token =
            self.status.remote.as_deref().is_some_and(|remote| {
                remote.starts_with("http://") || remote.starts_with("https://")
            });
        if needs_token && self.token_input.trim().is_empty() {
            return;
        }
        let quiet_edit = self
            .dirty_since
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(4));
        let pending_changes = self.status.changed > 0 || self.status.ahead > 0;
        let retry = self
            .last_attempt
            .map_or(true, |at| at.elapsed() >= Duration::from_secs(120))
            && pending_changes;
        // A clean vault still pulls now and then, so edits made on another
        // machine show up here without pressing anything.
        let pull_tick = self
            .last_attempt
            .map_or(true, |at| at.elapsed() >= Duration::from_secs(300));

        if quiet_edit || retry || pull_tick {
            self.start();
        }
    }

    fn request_status(&mut self) {
        let root = self.root.clone();
        if root.as_os_str().is_empty() || self.status_rx.is_some() || self.busy {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.status_rx = Some(rx);
        std::thread::spawn(move || {
            let status = sync::status(&root);
            let _ = tx.send((root, status));
        });
    }

    fn remember_token(&mut self) {
        let token = self.token_input.trim().to_string();
        if token.is_empty() || token == self.saved_token {
            return;
        }
        match sync::save_token(&token) {
            Ok(()) => {
                self.saved_token = token;
                self.notice = Some(("token saved".to_string(), true));
            }
            Err(err) => self.notice = Some((format!("could not save the token: {err}"), false)),
        }
    }

    fn start(&mut self) {
        self.start_work(false);
    }

    fn start_work(&mut self, connect: bool) {
        if self.busy || self.root.as_os_str().is_empty() {
            return;
        }
        self.remember_token();
        self.dirty_since = None;
        self.last_attempt = Some(Instant::now());
        self.busy = true;
        self.connecting = connect;
        self.notice = None;

        let root = self.root.clone();
        let token = self.token_input.trim().to_string();
        let remote = self.remote_input.trim().to_string();
        let (tx, rx) = mpsc::channel();
        self.work_rx = Some(rx);

        std::thread::spawn(move || {
            let result = if connect {
                sync::connect(&root, &remote, &token)
            } else {
                sync::sync(&root, &token)
            };
            let _ = tx.send(result.map(|outcome| describe(&outcome)));
        });
    }

    pub fn window(&mut self, ctx: &egui::Context, root: &Path) {
        if !self.open {
            return;
        }
        if self.root != root {
            self.opened(root);
        }
        let mut open = self.open;
        let mut wanted: Option<bool> = None;

        egui::Window::new("GitHub sync")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                wanted = self.controls(ui);
            });

        self.open = open;
        if let Some(connect) = wanted {
            self.start_work(connect);
        }
    }

    /// The same repository form on the app's settings page.
    pub fn settings_page(&mut self, ui: &mut egui::Ui, root: &Path) {
        if self.root != root {
            self.opened(root);
        }
        if let Some(connect) = self.controls(ui) {
            self.start_work(connect);
        }
    }

    /// Read the repository state, edit the remote and token, and start a sync.
    /// Returns `Some(true)` to connect and `Some(false)` to sync now.
    fn controls(&mut self, ui: &mut egui::Ui) -> Option<bool> {
        let mut wanted: Option<bool> = None;
        ui.label(
                    RichText::new(
                        "Each vault is its own git repository. Notes, journals and calendar events are pushed as plain text; images, audio and other large files go through Git LFS (when git-lfs is installed).",
                    )
                    .size(10.5)
                    .color(theme::text_dim()),
                );
        ui.add_space(8.0);
        ui_kit::hairline(ui);
        ui.add_space(6.0);

        egui::Grid::new("sync-status")
            .num_columns(2)
            .spacing([10.0, 3.0])
            .show(ui, |ui| {
                ui_kit::meta(ui, "repository");
                if self.status.connected() {
                    let branch = if self.status.branch.is_empty() {
                        "main".to_string()
                    } else {
                        self.status.branch.clone()
                    };
                    ui.label(
                        RichText::new(format!("connected · {branch}"))
                            .size(10.0)
                            .color(theme::ok()),
                    );
                } else if self.status.repo {
                    ui.label(
                        RichText::new("git repo, no remote")
                            .size(10.0)
                            .color(theme::warn()),
                    );
                } else {
                    ui.label(
                        RichText::new("not connected")
                            .size(10.0)
                            .color(theme::text_faint()),
                    );
                }
                ui.end_row();

                ui_kit::meta(ui, "remote");
                match &self.status.remote {
                    Some(remote) => ui.label(
                        RichText::new(remote.clone())
                            .size(10.0)
                            .monospace()
                            .color(theme::text_dim()),
                    ),
                    None => ui.label(RichText::new("—").size(10.0).color(theme::text_faint())),
                };
                ui.end_row();

                ui_kit::meta(ui, "changes");
                let changes = if self.status.changed == 0 {
                    "nothing to push".to_string()
                } else {
                    format!("{} file(s) to sync", self.status.changed)
                };
                let mut extra = changes;
                if self.status.ahead > 0 {
                    extra.push_str(&format!(" · {} ahead", self.status.ahead));
                }
                if self.status.behind > 0 {
                    extra.push_str(&format!(" · {} behind", self.status.behind));
                }
                ui.label(
                    RichText::new(extra)
                        .size(10.0)
                        .monospace()
                        .color(theme::text_dim()),
                );
                ui.end_row();

                ui_kit::meta(ui, "git lfs");
                ui.label(
                    RichText::new(if sync::lfs_available() {
                        "installed — large files use LFS"
                    } else {
                        "not installed — everything goes into git"
                    })
                    .size(10.0)
                    .color(if sync::lfs_available() {
                        theme::text_dim()
                    } else {
                        theme::warn()
                    }),
                );
                ui.end_row();
            });

        if let Some((text, ok)) = &self.notice {
            ui.add_space(6.0);
            ui.label(RichText::new(text).size(10.0).color(if *ok {
                theme::ok()
            } else {
                theme::danger()
            }));
        }

        ui.add_space(8.0);
        ui_kit::hairline(ui);
        ui.add_space(6.0);
        ui_kit::section(ui, "repository");
        ui.add_space(3.0);
        if self.status.connected() {
            ui_kit::meta(
                ui,
                "the remote is set in .git/config; edit to point elsewhere",
            );
        } else {
            ui.label(
                RichText::new("owner/repo, or a full GitHub URL. Create the repo empty on GitHub.")
                    .size(9.5)
                    .color(theme::text_faint()),
            );
        }
        ui.add_space(3.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.remote_input)
                .desired_width(f32::INFINITY)
                .hint_text("you/your-vault"),
        );

        ui.add_space(7.0);
        ui_kit::section(ui, "github token");
        ui.add_space(3.0);
        ui.label(
                    RichText::new(
                        "A fine-grained token with Contents: read and write on that repository. Stored in ~/.config/delta/github.json with owner-only permissions — never inside the vault, and never in the git remote.",
                    )
                    .size(9.5)
                    .color(theme::text_faint()),
                );
        ui.add_space(3.0);
        ui.add(
            egui::TextEdit::singleline(&mut self.token_input)
                .password(true)
                .desired_width(f32::INFINITY)
                .hint_text("ghp_… or github_pat_…"),
        );

        ui.add_space(7.0);
        ui.horizontal(|ui| {
            let mut auto = self.auto;
            if ui
                .checkbox(&mut auto, RichText::new("sync automatically").size(10.0))
                .on_hover_text(
                    "commit and push a few seconds after an edit, and pull changes made elsewhere",
                )
                .changed()
            {
                self.auto = auto;
            }
            if !self.saved_token.is_empty() {
                ui_kit::meta(ui, "token saved");
            }
        });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let connected = self.status.connected();
            let can_connect = !self.busy && !self.remote_input.trim().is_empty();
            if !connected {
                if ui
                    .add_enabled(
                        can_connect,
                        egui::Button::new(RichText::new("connect & push").size(11.0))
                            .rounding(theme::radius_sm()),
                    )
                    .clicked()
                {
                    wanted = Some(true);
                }
            } else {
                if ui
                    .add_enabled(
                        !self.busy,
                        egui::Button::new(RichText::new("sync now").size(11.0))
                            .rounding(theme::radius_sm()),
                    )
                    .clicked()
                {
                    wanted = Some(false);
                }
                if !self.remote_input.trim().is_empty()
                    && self
                        .status
                        .remote
                        .as_deref()
                        .is_some_and(|remote| remote != self.remote_input.trim())
                {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("change remote").size(10.0))
                                .rounding(theme::radius_sm()),
                        )
                        .on_hover_text("connect this vault to the repository above instead")
                        .clicked()
                    {
                        wanted = Some(true);
                    }
                }
            }
            if self.busy {
                ui.spinner();
                ui_kit::meta(
                    ui,
                    if self.connecting {
                        "connecting…"
                    } else {
                        "syncing…"
                    },
                );
            } else if self.auto && self.status.connected() {
                ui_kit::meta(ui, "auto-sync on");
            }
        });
        wanted
    }
}

fn describe(outcome: &sync::SyncOutcome) -> String {
    let mut parts = Vec::new();
    if outcome.committed > 0 {
        parts.push(format!("{} file(s) committed", outcome.committed));
    }
    if outcome.pulled {
        parts.push("pulled".to_string());
    }
    parts.push("pushed".to_string());
    format!("synced · {}", parts.join(" · "))
}

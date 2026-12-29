//! Right-hand assistant panel: streaming chat with a local Ollama model.
//!
//! Replies stream in token by token on a worker thread; the panel polls the
//! channel and re-renders the markdown as it grows. The composer and the
//! context meter are pinned to the bottom, so resizing the panel only ever
//! changes the message area. A settings view exposes the sampling parameters
//! and the context window, which is kept per model.

use crate::{ollama, theme, ui_kit, ui_markdown};
use egui::{Align, FontId, Layout, RichText, Rounding, Sense, Stroke, Vec2};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

struct Message {
    role: Role,
    text: String,
    /// The reasoning trace, kept separately from the answer.
    thinking: String,
    meta: Option<ReplyMeta>,
}

struct ReplyMeta {
    model: String,
    prompt_tokens: Option<u64>,
    eval_tokens: Option<u64>,
    seconds: Option<f32>,
    tok_per_second: Option<f32>,
    /// Estimated: Ollama folds reasoning into `eval_count`.
    thinking_tokens: Option<u64>,
}

/// What the thinking control is set to for one model.
#[derive(Clone, Debug, PartialEq)]
enum ThinkChoice {
    /// Leave it to the model (thinking models usually default to on).
    Default,
    Off,
    On,
    /// A named effort level the model advertises, such as `"high"`.
    Level(String),
}

impl ThinkChoice {
    fn to_think(&self) -> Option<ollama::Think> {
        match self {
            ThinkChoice::Default => None,
            ThinkChoice::Off => Some(ollama::Think::Off),
            ThinkChoice::On => Some(ollama::Think::On),
            ThinkChoice::Level(level) => Some(ollama::Think::Level(level.clone())),
        }
    }

    fn label(&self) -> &str {
        match self {
            ThinkChoice::Default => "default",
            ThinkChoice::Off => "off",
            ThinkChoice::On => "on",
            ThinkChoice::Level(level) => level,
        }
    }
}

/// Sampling and context settings for one model. Ollama reloads the model when
/// the context window changes, so these are kept per model name.
#[derive(Clone)]
struct ChatSettings {
    temperature: f32,
    top_p: f32,
    top_k: u32,
    repeat_penalty: f32,
    repeat_last_n: i32,
    presence_penalty: f32,
    frequency_penalty: f32,
    /// `-1` means "generate until the model stops".
    num_predict: i32,
    num_ctx: u32,
    seed: Option<i64>,
    system: String,
    think: ThinkChoice,
    /// Stop reasoning after roughly this many thinking tokens and answer
    /// without it; `-1` leaves thinking unrestricted.
    reasoning_budget: i32,
}

impl ChatSettings {
    fn defaults(num_ctx: u32) -> Self {
        Self {
            temperature: 0.8,
            top_p: 0.9,
            top_k: 40,
            repeat_penalty: 1.1,
            repeat_last_n: 64,
            presence_penalty: 0.0,
            frequency_penalty: 0.0,
            num_predict: -1,
            num_ctx,
            seed: None,
            system: String::new(),
            think: ThinkChoice::Default,
            reasoning_budget: -1,
        }
    }

    fn to_options(&self) -> ollama::ChatOptions {
        ollama::ChatOptions {
            temperature: self.temperature,
            top_p: self.top_p,
            top_k: self.top_k,
            repeat_penalty: self.repeat_penalty,
            repeat_last_n: self.repeat_last_n,
            presence_penalty: self.presence_penalty,
            frequency_penalty: self.frequency_penalty,
            num_ctx: self.num_ctx,
            num_predict: if self.num_predict < 0 {
                None
            } else {
                Some(self.num_predict)
            },
            seed: self.seed,
            think: self.think.to_think(),
        }
    }
}

enum ChatEvent {
    Delta { thinking: bool, text: String },
    Done(ollama::ChatReply),
    Failed(String),
}

pub struct ChatState {
    pub open: bool,
    models: Vec<String>,
    model: String,
    messages: Vec<Message>,
    settings: HashMap<String, ChatSettings>,
    model_info: ollama::ModelInfo,
    info_rx: Option<Receiver<(String, Result<ollama::ModelInfo, String>)>>,
    input: String,
    error: Option<String>,
    pending: bool,
    stopping: bool,
    show_settings: bool,
    /// Tokens reported by Ollama for the last reply, and how many messages
    /// that measurement covers.
    measured: Option<(u64, usize)>,
    models_rx: Option<Receiver<Result<Vec<String>, String>>>,
    chat_rx: Option<Receiver<ChatEvent>>,
    cancel: Arc<AtomicBool>,
    requested_models: bool,
}

impl ChatState {
    pub fn new() -> Self {
        Self {
            // Closed until the user opens it from the top bar.
            open: false,
            models: Vec::new(),
            model: String::new(),
            messages: Vec::new(),
            settings: HashMap::new(),
            model_info: ollama::ModelInfo::default(),
            info_rx: None,
            input: String::new(),
            error: None,
            pending: false,
            stopping: false,
            show_settings: false,
            measured: None,
            models_rx: None,
            chat_rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            requested_models: false,
        }
    }

    pub fn panel(&mut self, ui: &mut egui::Ui) {
        self.ensure_models();
        self.poll(ui.ctx());

        self.header(ui);

        egui::TopBottomPanel::bottom("ollama-chat-composer")
            .frame(egui::Frame::none())
            .show_inside(ui, |ui| {
                self.composer(ui);
            });

        let settings_open = self.show_settings;
        let close_settings = egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show_inside(ui, |ui| {
                if settings_open {
                    self.settings_view(ui)
                } else {
                    self.message_list(ui);
                    false
                }
            })
            .inner;
        if close_settings {
            self.show_settings = false;
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui_kit::section(ui, "assistant");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let settings_open = self.show_settings;
                if ui_kit::text_button(ui, "settings", settings_open)
                    .on_hover_text("sampling, context window and system prompt")
                    .clicked()
                {
                    self.show_settings = !self.show_settings;
                }
                let copy_ready = !self.messages.is_empty();
                let copy_id = egui::Id::new("chat-copy-all");
                let copied_at: Option<f64> = ui.data(|data| data.get_temp(copy_id));
                let now = ui.input(|input| input.time);
                let copied = copied_at.is_some_and(|at| now - at < 1.5);
                let label = if copied { "copied" } else { "copy" };
                let color = if copied { theme::ok() } else { theme::text_dim() };
                if ui
                    .add_enabled(
                        copy_ready,
                        egui::Button::new(RichText::new(label).size(10.0).color(color))
                            .frame(false),
                    )
                    .on_hover_text("copy the whole conversation as markdown")
                    .clicked()
                {
                    let transcript = self.transcript();
                    ui.output_mut(|output| output.copied_text = transcript);
                    ui.data_mut(|data| data.insert_temp(copy_id, now));
                    ui.ctx().request_repaint_after(Duration::from_millis(1600));
                }
                if ui
                    .add_enabled(
                        !self.pending && !self.messages.is_empty(),
                        egui::Button::new(RichText::new("clear").size(10.0)).frame(false),
                    )
                    .clicked()
                {
                    self.clear();
                }
                if ui_kit::text_button(ui, "hide", false)
                    .on_hover_text("fold the assistant away; the chat icon brings it back")
                    .clicked()
                {
                    self.open = false;
                }
            });
        });

        ui.add_space(3.0);
        let width = ui.available_width();
        let mut chosen = self.model.clone();
        let combo = egui::ComboBox::from_id_salt("ollama-model")
            .selected_text(if chosen.is_empty() {
                "no model found".to_string()
            } else {
                chosen.clone()
            })
            .width(width)
            .show_ui(ui, |ui| {
                if self.models.is_empty() {
                    ui.label(
                        RichText::new("No models installed")
                            .size(10.5)
                            .color(theme::text_faint()),
                    );
                }
                for name in &self.models {
                    if ui.selectable_label(self.model == *name, name).clicked() {
                        chosen = name.clone();
                    }
                }
            });
        combo.response.on_hover_text(if self.model.is_empty() {
            "no model selected".to_string()
        } else {
            self.model.clone()
        });
        if chosen != self.model {
            self.select_model(chosen);
        }

        let mut meta = format!("ollama · {}", ollama::server_label());
        if let Some(size) = &self.model_info.parameter_size {
            meta.push_str(" · ");
            meta.push_str(size);
        }
        ui_kit::meta(ui, meta);

        if let Some(err) = &self.error {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(err).size(10.0).color(theme::danger())).wrap());
        }
        ui.add_space(2.0);
    }

    fn message_list(&mut self, ui: &mut egui::Ui) {
        let mut regenerate = false;
        let pending = self.pending;
        let last_index = self.messages.len().saturating_sub(1);
        // Measured before the scroll area: inside it the width can be the
        // unclipped content width, and long lines then paint past a narrow
        // panel instead of wrapping.
        let width = ui.available_width();
        egui::ScrollArea::vertical()
            .id_salt("ollama-chat-scroll")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(width);
                if self.messages.is_empty() {
                    empty_state(ui);
                    return;
                }
                for (index, message) in self.messages.iter().enumerate() {
                    match message.role {
                        Role::User => user_bubble(ui, &message.text),
                        Role::Assistant => {
                            let can_retry = index == last_index && !pending;
                            if assistant_block(ui, index, message, can_retry) {
                                regenerate = true;
                            }
                        }
                    }
                    ui.add_space(6.0);
                }
                if pending {
                    let thinking_only = matches!(
                        self.messages.last(),
                        Some(message)
                            if message.role == Role::Assistant
                                && message.meta.is_none()
                                && message.text.trim().is_empty()
                                && !message.thinking.is_empty()
                    );
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui_kit::meta(
                            ui,
                            if self.stopping {
                                "stopping…"
                            } else if thinking_only {
                                "thinking…"
                            } else {
                                "generating…"
                            },
                        );
                    });
                    ui.add_space(2.0);
                }
            });
        if regenerate {
            self.regenerate();
        }
    }

    /// A full-panel view for the generation options, so the controls stay
    /// readable in a 280 px side panel. Returns true when the user is done.
    fn settings_view(&mut self, ui: &mut egui::Ui) -> bool {
        let mut close = false;
        egui::ScrollArea::vertical()
            .id_salt("ollama-chat-settings")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                close = self.settings_body(ui, true);
            });
        close
    }

    /// The same generation controls on the app's settings page. No scroll area
    /// of its own: that page already scrolls.
    pub fn settings_page(&mut self, ui: &mut egui::Ui) {
        self.ensure_models();
        self.poll(ui.ctx());

        let mut chosen = self.model.clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new("model").size(10.0).color(theme::text_dim()));
            egui::ComboBox::from_id_salt("ollama-settings-model")
                .selected_text(if chosen.is_empty() {
                    "no model found".to_string()
                } else {
                    chosen.clone()
                })
                .width(260.0)
                .show_ui(ui, |ui| {
                    if self.models.is_empty() {
                        ui.label(
                            RichText::new("No models installed")
                                .size(10.5)
                                .color(theme::text_faint()),
                        );
                    }
                    for name in &self.models {
                        if ui.selectable_label(self.model == *name, name).clicked() {
                            chosen = name.clone();
                        }
                    }
                });
            ui_kit::meta(ui, ollama::server_label());
        });
        if chosen != self.model {
            self.select_model(chosen);
        }

        if let Some(err) = &self.error {
            ui.add_space(4.0);
            ui.label(RichText::new(err).size(10.0).color(theme::danger()));
        }

        ui.add_space(8.0);
        let _ = self.settings_body(ui, false);
    }

    fn settings_body(&mut self, ui: &mut egui::Ui, with_back: bool) -> bool {
        let model = self.model.clone();
        let default_ctx = self.default_ctx();
        let model_max = self.model_info.context_length;
        let thinking = self.thinking_info();
        let checking_model = self.info_rx.is_some();
        let mut settings = self.settings_for(&model);
        let mut max_ctx = model_max
            .unwrap_or(32_768)
            .clamp(512, 262_144)
            .min(u32::MAX as u64) as u32;
        max_ctx = max_ctx.max(settings.num_ctx).max(512);
        let mut reset = false;
        let mut close = false;

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui_kit::section(ui, "sampling");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if with_back
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("back to chat")
                                    .size(9.0)
                                    .color(theme::text_dim()),
                            )
                            .frame(false),
                        )
                        .clicked()
                {
                    close = true;
                }
                if ui
                    .add(
                        egui::Button::new(RichText::new("reset").size(9.0).color(theme::text_dim()))
                            .frame(false),
                    )
                    .on_hover_text("restore the defaults for this model")
                    .clicked()
                {
                    reset = true;
                }
            });
        });
        ui.add_space(2.0);

        slider_f32(
            ui,
            "temperature",
            &mut settings.temperature,
            0.0..=2.0,
            0.05,
            2,
        );
        slider_f32(ui, "top p", &mut settings.top_p, 0.0..=1.0, 0.01, 2);
        slider_u32(ui, "top k", &mut settings.top_k, 0..=100);
        slider_f32(
            ui,
            "repeat penalty",
            &mut settings.repeat_penalty,
            0.5..=2.0,
            0.05,
            2,
        );
        slider_i32(
            ui,
            "repeat last n",
            &mut settings.repeat_last_n,
            0..=512,
            |value| value.to_string(),
        );
        slider_f32(
            ui,
            "presence penalty",
            &mut settings.presence_penalty,
            -2.0..=2.0,
            0.1,
            1,
        );
        slider_f32(
            ui,
            "frequency penalty",
            &mut settings.frequency_penalty,
            -2.0..=2.0,
            0.1,
            1,
        );
        slider_i32(
            ui,
            "max tokens",
            &mut settings.num_predict,
            -1..=4096,
            |value| {
                if value < 0 {
                    "no limit".to_string()
                } else {
                    value.to_string()
                }
            },
        );

        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let mut fixed = settings.seed.is_some();
            if ui
                .checkbox(&mut fixed, RichText::new("fixed seed").size(10.0))
                .changed()
            {
                settings.seed = if fixed { Some(42) } else { None };
            }
            if let Some(seed) = settings.seed.as_mut() {
                ui.add(egui::DragValue::new(seed).speed(1.0));
            }
        });

        ui.add_space(6.0);
        ui_kit::hairline(ui);
        ui.add_space(6.0);
        ui_kit::section(ui, "reasoning");
        ui.add_space(2.0);
        match &thinking {
            None if checking_model => {
                ui_kit::meta(ui, "checking the model's reasoning support…");
            }
            None => {
                ui_kit::meta(ui, "this model does not support thinking");
            }
            Some(info) => {
                let mut choices = vec![ThinkChoice::Default];
                if info.toggle {
                    choices.push(ThinkChoice::On);
                }
                choices.push(ThinkChoice::Off);
                for level in &info.levels {
                    choices.push(ThinkChoice::Level(level.clone()));
                }
                ui.horizontal_wrapped(|ui| {
                    for choice in &choices {
                        if ui
                            .selectable_label(
                                &settings.think == choice,
                                RichText::new(choice.label()).size(9.5),
                            )
                            .clicked()
                        {
                            settings.think = choice.clone();
                        }
                    }
                });
                if settings.think != ThinkChoice::Off {
                    ui.add_space(2.0);
                    slider_i32(
                        ui,
                        "reasoning budget",
                        &mut settings.reasoning_budget,
                        -1..=8192,
                        |value| {
                            if value < 0 {
                                "no limit".to_string()
                            } else {
                                format!("{} tok", fmt_tokens(value as u64))
                            }
                        },
                    );
                    ui_kit::meta(ui, "past the budget the answer is written without thinking");
                }
                if let Some(default) = &info.default {
                    let name = match default {
                        ollama::Think::Off => "off".to_string(),
                        ollama::Think::On => "on".to_string(),
                        ollama::Think::Level(level) => level.clone(),
                    };
                    ui_kit::meta(ui, format!("model default: {name}"));
                }
                ui_kit::meta(ui, "reasoning counts toward max tokens");
            }
        }

        ui.add_space(6.0);
        ui_kit::hairline(ui);
        ui.add_space(6.0);
        ui_kit::section(ui, "context");
        ui.add_space(2.0);
        setting_label(
            ui,
            "window",
            &format!("{} tok", fmt_tokens(settings.num_ctx as u64)),
        );
        ui.spacing_mut().slider_width = (ui.available_width() - 6.0).max(60.0);
        ui.add(
            egui::Slider::new(&mut settings.num_ctx, 512..=max_ctx)
                .logarithmic(true)
                .integer()
                .show_value(false),
        );
        ui.add_space(2.0);
        match model_max {
            Some(max) => {
                ui.horizontal(|ui| {
                    ui_kit::meta(ui, format!("model max {}", fmt_tokens(max)));
                    if settings.num_ctx < max as u32 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("use max")
                                            .size(9.0)
                                            .monospace()
                                            .color(theme::text_faint()),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("use the model's full context window")
                                .clicked()
                            {
                                settings.num_ctx = (max.min(u32::MAX as u64) as u32).max(512);
                            }
                        });
                    }
                });
            }
            None => ui_kit::meta(ui, "model context unknown"),
        }
        ui.add_space(6.0);

        ui_kit::section(ui, "system prompt");
        ui.add_space(2.0);
        egui::Frame::none()
            .fill(theme::bg_field())
            .stroke(Stroke::NONE)
            .rounding(theme::radius_control())
            .inner_margin(egui::Margin::symmetric(8.0, 6.0))
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut settings.system)
                        .id_salt("ollama-chat-system")
                        .frame(false)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text("Optional instructions sent before every reply"),
                );
            });
        ui.add_space(5.0);
        ui_kit::meta(
            ui,
            "applies to the next reply · a new window reloads the model",
        );

        if reset {
            settings = ChatSettings::defaults(default_ctx);
        }
        self.settings.insert(model, settings);
        close
    }

    fn composer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui_kit::hairline(ui);
        ui.add_space(5.0);
        self.context_meter(ui);
        ui.add_space(4.0);
        ui_kit::hairline(ui);
        ui.add_space(5.0);

        let input_id = egui::Id::new("ollama-chat-input");
        let focused = ui.memory(|memory| memory.has_focus(input_id));
        // Enter sends; Shift+Enter still inserts a newline.
        let enter = focused
            && !self.pending
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));

        // Composer: one quiet single surface, no border, no shadow.
        egui::Frame::none()
            .fill(theme::bg_field())
            .stroke(Stroke::NONE)
            .rounding(theme::radius_surface())
            .inner_margin(egui::Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.input)
                        .id(input_id)
                        .frame(false)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text("Ask a local model — Enter to send"),
                );
            });

        ui.add_space(4.0);
        let can_send = !self.input.trim().is_empty() && !self.pending && !self.model.is_empty();
        let mut send = enter && can_send;
        ui.horizontal(|ui| {
            if self.pending {
                ui.spinner();
                ui_kit::meta(ui, "streaming");
            } else {
                ui_kit::meta(
                    ui,
                    format!("{} tok window", fmt_tokens(self.num_ctx() as u64)),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.pending {
                    let label = if self.stopping { "stopping…" } else { "Stop" };
                    if ui
                        .add_enabled(
                            !self.stopping,
                            egui::Button::new(RichText::new(label).size(10.5))
                                .rounding(theme::radius_sm()),
                        )
                        .clicked()
                    {
                        self.stop();
                    }
                } else if ui
                    .add_enabled(
                        can_send,
                        egui::Button::new(RichText::new("Send").size(10.5))
                            .rounding(theme::radius_sm()),
                    )
                    .clicked()
                {
                    send = true;
                }
            });
        });

        if send {
            self.send();
        }
        if self.pending || self.models_rx.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(60));
        }
    }

    /// Thin bar and a token count, so the remaining context is visible while
    /// typing. The number is exact after a reply (Ollama reports prompt/eval
    /// counts) and a character-based estimate before the first one.
    fn context_meter(&self, ui: &mut egui::Ui) {
        let window = self.num_ctx().max(1) as u64;
        let used = self.context_tokens();
        let ratio = (used as f32 / window as f32).clamp(0.0, 1.0);
        let color = if ratio >= 0.9 {
            theme::danger()
        } else if ratio >= 0.7 {
            theme::warn()
        } else {
            theme::accent_soft()
        };
        let left = window.saturating_sub(used);

        // A phone-width panel cannot hold the label, the numbers and the bar:
        // the bar alone still says how full the window is.
        let roomy = ui.available_width() > 420.0;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("context")
                    .size(9.5)
                    .color(theme::text_faint()),
            );
            if !roomy {
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let text = if ratio >= 0.999 {
                    format!("~{} / {} · full", fmt_tokens(used), fmt_tokens(window))
                } else {
                    format!(
                        "~{} / {} · {} left",
                        fmt_tokens(used),
                        fmt_tokens(window),
                        fmt_tokens(left)
                    )
                };
                ui.label(
                    RichText::new(text)
                        .size(9.0)
                        .monospace()
                        .color(theme::text_faint()),
                );
            });
        });
        ui.add_space(2.0);
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 3.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, theme::radius_pill(), theme::bg_control());
        if ratio > 0.0 {
            let filled = egui::Rect::from_min_size(
                rect.min,
                Vec2::new((rect.width() * ratio).max(2.0), rect.height()),
            );
            ui.painter().rect_filled(filled, theme::radius_pill(), color);
        }
    }

    fn ensure_models(&mut self) {
        if !self.requested_models {
            self.fetch_models();
        }
    }

    fn fetch_models(&mut self) {
        self.requested_models = true;
        let (tx, rx) = mpsc::channel();
        self.models_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(ollama::list_models());
        });
    }

    fn fetch_model_info(&mut self) {
        let model = self.model.clone();
        if model.is_empty() {
            self.model_info = ollama::ModelInfo::default();
            return;
        }
        self.model_info = ollama::ModelInfo::default();
        let (tx, rx) = mpsc::channel();
        self.info_rx = Some(rx);
        std::thread::spawn(move || {
            let info = ollama::model_info(&model);
            let _ = tx.send((model, info));
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = self.models_rx.take() {
            match rx.try_recv() {
                Ok(Ok(models)) => {
                    self.models = models;
                    if self.models.is_empty() {
                        self.error = Some(
                            "No models installed. Pull one with `ollama pull llama3.2`."
                                .to_string(),
                        );
                    } else {
                        self.error = None;
                        if !self.models.iter().any(|name| name == &self.model) {
                            self.select_model(self.models[0].clone());
                        }
                    }
                }
                Ok(Err(err)) => self.error = Some(err),
                Err(TryRecvError::Empty) => {
                    self.models_rx = Some(rx);
                    ctx.request_repaint_after(Duration::from_millis(200));
                }
                Err(TryRecvError::Disconnected) => {
                    self.error = Some("Could not load the Ollama model list.".to_string());
                }
            }
        }

        if let Some(rx) = self.info_rx.take() {
            match rx.try_recv() {
                Ok((model, info)) => {
                    if model == self.model {
                        self.model_info = info.unwrap_or_default();
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.info_rx = Some(rx);
                    ctx.request_repaint_after(Duration::from_millis(150));
                }
                Err(TryRecvError::Disconnected) => {}
            }
        }

        if let Some(rx) = self.chat_rx.take() {
            loop {
                match rx.try_recv() {
                    Ok(ChatEvent::Delta { thinking, text }) => {
                        if text.is_empty() {
                            continue;
                        }
                        let streaming = matches!(
                            self.messages.last(),
                            Some(message) if message.role == Role::Assistant && message.meta.is_none()
                        );
                        if streaming {
                            if let Some(message) = self.messages.last_mut() {
                                if thinking {
                                    message.thinking.push_str(&text);
                                } else {
                                    message.text.push_str(&text);
                                }
                            }
                        } else {
                            let (text, thinking) = if thinking {
                                (String::new(), text)
                            } else {
                                (text, String::new())
                            };
                            self.messages.push(Message {
                                role: Role::Assistant,
                                text,
                                thinking,
                                meta: None,
                            });
                        }
                    }
                    Ok(ChatEvent::Done(reply)) => {
                        self.pending = false;
                        self.stopping = false;
                        let tok_per_second = reply.tokens_per_second();
                        let ollama::ChatReply {
                            text,
                            thinking,
                            prompt_tokens,
                            eval_tokens,
                            total_seconds,
                            ..
                        } = reply;
                        let meta = ReplyMeta {
                            model: short_model(&self.model),
                            prompt_tokens,
                            eval_tokens,
                            seconds: total_seconds,
                            tok_per_second,
                            thinking_tokens: if thinking.trim().is_empty() {
                                None
                            } else {
                                Some(estimated_tokens(&thinking))
                            },
                        };
                        let streaming = matches!(
                            self.messages.last(),
                            Some(message) if message.role == Role::Assistant && message.meta.is_none()
                        );
                        if text.trim().is_empty() && thinking.trim().is_empty() {
                            if streaming {
                                self.messages.pop();
                            }
                            self.measured = None;
                        } else if streaming {
                            if let Some(message) = self.messages.last_mut() {
                                message.text = text;
                                message.thinking = thinking;
                                message.meta = Some(meta);
                            }
                            self.measured =
                                measured_context(prompt_tokens, eval_tokens, self.messages.len());
                        } else {
                            self.messages.push(Message {
                                role: Role::Assistant,
                                text,
                                thinking,
                                meta: Some(meta),
                            });
                            self.measured =
                                measured_context(prompt_tokens, eval_tokens, self.messages.len());
                        }
                        break;
                    }
                    Ok(ChatEvent::Failed(err)) => {
                        self.pending = false;
                        self.stopping = false;
                        let empty = matches!(
                            self.messages.last(),
                            Some(message) if message.role == Role::Assistant && message.meta.is_none()
                                && message.text.trim().is_empty()
                        );
                        if empty {
                            self.messages.pop();
                        } else if let Some(message) = self.messages.last_mut() {
                            // Keep a stopped partial reply readable, but it is
                            // no longer streaming.
                            if message.role == Role::Assistant && message.meta.is_none() {
                                message.meta = Some(ReplyMeta {
                                    model: short_model(&self.model),
                                    prompt_tokens: None,
                                    eval_tokens: None,
                                    seconds: None,
                                    tok_per_second: None,
                                    thinking_tokens: None,
                                });
                            }
                        }
                        self.error = Some(err);
                        break;
                    }
                    Err(TryRecvError::Empty) => {
                        self.chat_rx = Some(rx);
                        ctx.request_repaint_after(Duration::from_millis(50));
                        break;
                    }
                    Err(TryRecvError::Disconnected) => {
                        self.pending = false;
                        self.stopping = false;
                        self.error = Some("The Ollama request ended unexpectedly.".to_string());
                        break;
                    }
                }
            }
        }

        if self.pending {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn send(&mut self) {
        let text = self.input.trim().to_string();
        if text.is_empty() || self.pending {
            return;
        }
        if self.model.is_empty() {
            self.error = Some("No Ollama model is selected.".to_string());
            return;
        }
        self.messages.push(Message {
            role: Role::User,
            text,
            thinking: String::new(),
            meta: None,
        });
        self.input.clear();
        self.begin_request();
    }

    /// Drop the last reply and ask the model again for the same prompt, which
    /// is the usual way to sample a different answer.
    fn regenerate(&mut self) {
        if self.pending {
            return;
        }
        if matches!(self.messages.last(), Some(message) if message.role == Role::Assistant) {
            self.messages.pop();
            self.measured = None;
        }
        if matches!(self.messages.last(), Some(message) if message.role == Role::User) {
            self.begin_request();
        }
    }

    fn begin_request(&mut self) {
        if self.model.is_empty() {
            self.error = Some("No Ollama model is selected.".to_string());
            return;
        }
        let turns = self.turns();
        let model = self.model.clone();
        let mut options = self.settings().to_options();
        if !self.supports_thinking() {
            options.think = None;
        }
        let reasoning_budget = self.settings().reasoning_budget;
        let budget =
            if matches!(options.think.as_ref(), Some(ollama::Think::Off)) || reasoning_budget < 0 {
                None
            } else {
                Some(reasoning_budget as u32)
            };
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = cancel.clone();
        let (tx, rx) = mpsc::channel();
        self.chat_rx = Some(rx);
        self.pending = true;
        self.stopping = false;
        self.error = None;
        std::thread::spawn(move || {
            let result = run_turn(&model, &turns, &options, budget, &cancel, |chunk| {
                let event = match chunk {
                    ollama::Chunk::Thinking(text) => ChatEvent::Delta {
                        thinking: true,
                        text: text.to_string(),
                    },
                    ollama::Chunk::Text(text) => ChatEvent::Delta {
                        thinking: false,
                        text: text.to_string(),
                    },
                };
                let _ = tx.send(event);
            });
            let event = match result {
                Ok(reply) => ChatEvent::Done(reply),
                Err(err) => ChatEvent::Failed(err),
            };
            let _ = tx.send(event);
        });
    }

    fn stop(&mut self) {
        if self.pending && !self.stopping {
            self.stopping = true;
            self.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn clear(&mut self) {
        self.messages.clear();
        self.measured = None;
        self.error = None;
    }

    fn select_model(&mut self, model: String) {
        if model == self.model {
            return;
        }
        self.model = model;
        self.error = None;
        self.measured = None;
        self.fetch_model_info();
    }

    fn turns(&self) -> Vec<(String, String)> {
        let mut turns = Vec::new();
        let system = self.settings().system;
        if !system.trim().is_empty() {
            turns.push(("system".to_string(), system));
        }
        for message in &self.messages {
            let role = match message.role {
                Role::User => "user",
                Role::Assistant => "assistant",
            };
            turns.push((role.to_string(), message.text.clone()));
        }
        turns
    }

    fn transcript(&self) -> String {
        let mut out = String::new();
        for message in &self.messages {
            match message.role {
                Role::User => out.push_str("### you\n\n"),
                Role::Assistant => {
                    let name = message
                        .meta
                        .as_ref()
                        .map(|meta| short_model(&meta.model))
                        .unwrap_or_else(|| "assistant".to_string());
                    out.push_str(&format!("### {name}\n\n"));
                }
            }
            out.push_str(message.text.trim());
            out.push_str("\n\n");
        }
        out.trim_end().to_string()
    }

    /// The thinking controls this model advertises, if it can think at all.
    fn thinking_info(&self) -> Option<ollama::ThinkingInfo> {
        if let Some(info) = &self.model_info.thinking {
            return info.supports().then(|| info.clone());
        }
        if self
            .model_info
            .capabilities
            .iter()
            .any(|capability| capability == "thinking")
        {
            // The capability is advertised but the metadata is missing, so
            // offer the plain on/off switch.
            return Some(ollama::ThinkingInfo {
                levels: Vec::new(),
                toggle: true,
                default: Some(ollama::Think::On),
            });
        }
        None
    }

    fn supports_thinking(&self) -> bool {
        self.thinking_info().is_some()
    }

    fn settings(&self) -> ChatSettings {
        self.settings_for(&self.model)
    }

    fn settings_for(&self, model: &str) -> ChatSettings {
        self.settings
            .get(model)
            .cloned()
            .unwrap_or_else(|| ChatSettings::defaults(self.default_ctx()))
    }

    fn num_ctx(&self) -> u32 {
        self.settings
            .get(&self.model)
            .map_or_else(|| self.default_ctx(), |settings| settings.num_ctx)
    }

    /// Ollama's own default window is small, so a new model starts at its
    /// context length capped to 8k; the settings view can raise it to the max.
    fn default_ctx(&self) -> u32 {
        let max = self.model_info.context_length.unwrap_or(8192);
        max.clamp(2048, 8192) as u32
    }

    fn context_tokens(&self) -> u64 {
        let mut total = 0u64;
        let mut start = 0usize;
        if let Some((tokens, covered)) = self.measured {
            total = tokens;
            start = covered.min(self.messages.len());
        } else {
            let system = self.settings().system;
            if !system.trim().is_empty() {
                total += estimate_tokens(&system);
            }
        }
        for message in &self.messages[start..] {
            total += estimate_tokens(&message.text);
        }
        total
    }
}

/// Run one turn, enforcing the client-side reasoning budget: when the model
/// thinks past it, ask again with thinking turned off so the user still gets an
/// answer. The reasoning trace of both passes is kept.
fn run_turn<F>(
    model: &str,
    messages: &[(String, String)],
    options: &ollama::ChatOptions,
    budget: Option<u32>,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<ollama::ChatReply, String>
where
    F: FnMut(ollama::Chunk<'_>),
{
    let mut reply = ollama::chat_stream(model, messages, options, budget, cancel, &mut on_chunk)?;
    if reply.budget_exhausted {
        let mut fallback = options.clone();
        fallback.think = Some(ollama::Think::Off);
        let answer = ollama::chat_stream(model, messages, &fallback, None, cancel, |chunk| {
            if let ollama::Chunk::Text(text) = chunk {
                on_chunk(ollama::Chunk::Text(text));
            }
        })?;
        reply.text = answer.text;
        reply.eval_tokens = answer.eval_tokens;
        reply.prompt_tokens = answer.prompt_tokens.or(reply.prompt_tokens);
        reply.eval_seconds = answer.eval_seconds;
        reply.total_seconds = match (reply.total_seconds, answer.total_seconds) {
            (Some(first), Some(second)) => Some(first + second),
            (first, second) => second.or(first),
        };
    }
    Ok(reply)
}

fn measured_context(
    prompt: Option<u64>,
    eval: Option<u64>,
    messages: usize,
) -> Option<(u64, usize)> {
    match (prompt, eval) {
        (Some(prompt), Some(eval)) => Some((prompt + eval, messages)),
        (Some(prompt), None) => Some((prompt, messages.saturating_sub(1))),
        _ => None,
    }
}

/// Rough token count for text Ollama has not measured yet: about four
/// characters per token plus a little per-message framing.
fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() as u64 + 3) / 4 + 4
}

/// Reasoning lengths are not reported separately, so this matches the budget
/// accounting in the Ollama client.
fn estimated_tokens(text: &str) -> u64 {
    text.chars().count() as u64 / 4 + 1
}

fn fmt_tokens(value: u64) -> String {
    if value >= 1024 && value % 1024 == 0 {
        format!("{}k", value / 1024)
    } else if value >= 1000 {
        format!("{:.1}k", value as f32 / 1000.0)
    } else {
        value.to_string()
    }
}

fn short_model(model: &str) -> String {
    let tail = model.rsplit('/').next().unwrap_or(model);
    if tail.chars().count() > 24 {
        let mut out: String = tail.chars().take(23).collect();
        out.push('…');
        out
    } else {
        tail.to_string()
    }
}

fn setting_label(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(10.0).color(theme::text_dim()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .size(9.5)
                    .monospace()
                    .color(theme::text_faint()),
            );
        });
    });
}

fn slider_f32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f64,
    decimals: usize,
) {
    setting_label(ui, label, &format!("{:.*}", decimals, value));
    ui.spacing_mut().slider_width = (ui.available_width() - 6.0).max(60.0);
    ui.add(
        egui::Slider::new(value, range)
            .step_by(step)
            .show_value(false),
    );
    ui.add_space(3.0);
}

fn slider_u32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) {
    setting_label(ui, label, &value.to_string());
    ui.spacing_mut().slider_width = (ui.available_width() - 6.0).max(60.0);
    ui.add(egui::Slider::new(value, range).show_value(false));
    ui.add_space(3.0);
}

fn slider_i32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    format: impl Fn(i32) -> String,
) {
    setting_label(ui, label, &format(*value));
    ui.spacing_mut().slider_width = (ui.available_width() - 6.0).max(60.0);
    ui.add(egui::Slider::new(value, range).show_value(false));
    ui.add_space(3.0);
}

fn empty_state(ui: &mut egui::Ui) {
    ui.add_space(14.0);
    // A phone-width panel gets the same lines left-aligned: centred text in a
    // layout this narrow is where the sentences started spilling sideways.
    let width = (ui.available_width() - 10.0).max(120.0);
    let narrow = width < 420.0;

    let lines = |ui: &mut egui::Ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(26.0, 26.0), Sense::hover());
        ui_kit::draw_icon(ui.painter(), rect, ui_kit::Icon::Chat, theme::text_faint());
        ui.add_space(6.0);
        ui.label(
            RichText::new("Chat with a local model")
                .size(11.5)
                .color(theme::text_dim()),
        );
        ui.add_space(3.0);
        ui.add(
            egui::Label::new(
                RichText::new("Replies stream here as markdown. Nothing leaves this computer.")
                    .size(10.0)
                    .color(theme::text_faint()),
            )
            .wrap(),
        );
        ui.add_space(3.0);
        ui.add(
            egui::Label::new(
                RichText::new("Sampling and the context window live in settings.")
                    .size(10.0)
                    .color(theme::text_faint()),
            )
            .wrap(),
        );
    };

    if narrow {
        ui.set_max_width(width);
        lines(ui);
    } else {
        ui.vertical_centered(|ui| {
            ui.set_max_width(width);
            lines(ui);
        });
    }
}

/// A right-aligned bubble sized to its measured text, so it always wraps inside
/// the panel instead of spilling out of it.
fn user_bubble(ui: &mut egui::Ui, text: &str) {
    let width = ui.available_width();
    let max_text = (width * 0.78).max(80.0);
    let font = FontId::proportional(11.5);
    let galley = ui.fonts(|fonts| fonts.layout(text.to_string(), font, theme::text(), max_text));
    let size = Vec2::new(galley.rect.width() + 18.0, galley.rect.height() + 12.0);
    let (row, _) = ui.allocate_exact_size(Vec2::new(width, size.y.max(24.0)), Sense::hover());
    let min = egui::pos2(row.right() - size.x, row.top());
    let rect = egui::Rect::from_min_size(min, size);
    // User messages: soft neutral fill, no border; accent stays for actions.
    ui.painter()
        .rect_filled(rect, theme::radius_surface(), theme::bg_control());
    ui.painter()
        .galley(min + Vec2::new(9.0, 6.0), galley, theme::text());
}

fn assistant_block(ui: &mut egui::Ui, index: usize, message: &Message, can_retry: bool) -> bool {
    let width = ui.available_width();
    let mut retry = false;
    // Assistant prose sits directly on the canvas: no outer box, no tint.
    egui::Frame::none()
        .inner_margin(egui::Margin::symmetric(0.0, 4.0))
        .show(ui, |ui| {
            ui.set_width(width.max(80.0));
            ui.horizontal(|ui| {
                let label = message
                    .meta
                    .as_ref()
                    .map(|meta| short_model(&meta.model))
                    .unwrap_or_else(|| "assistant".to_string());
                ui.label(
                    RichText::new(label)
                        .size(9.5)
                        .monospace()
                        .color(theme::text_faint()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if can_retry
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("retry")
                                        .size(9.0)
                                        .monospace()
                                        .color(theme::text_faint()),
                                )
                                .frame(false),
                            )
                            .on_hover_text("generate this reply again")
                            .clicked()
                    {
                        retry = true;
                    }
                    copy_action(ui, egui::Id::new(("chat-copy", index)), &message.text);
                });
            });
            if !message.thinking.trim().is_empty() {
                thinking_block(ui, index, message, message.meta.is_none());
            }
            ui.add_space(3.0);
            ui.push_id(index, |ui| {
                ui_markdown::show(ui, &message.text, None);
            });
            if let Some(line) = message.meta.as_ref().and_then(meta_line) {
                ui.add_space(3.0);
                ui_kit::meta(ui, line);
            }
        });
    retry
}

/// The reasoning trace above a reply: live and expanded while the model is
/// thinking, collapsed once the answer arrives, always expandable.
fn thinking_block(ui: &mut egui::Ui, index: usize, message: &Message, streaming: bool) {
    let id = egui::Id::new(("chat-thinking-open", index));
    let mut open: bool = ui.data(|data| data.get_temp(id)).unwrap_or(streaming);
    let still_thinking = streaming && message.text.trim().is_empty();
    let tokens = estimated_tokens(&message.thinking);

    ui.add_space(3.0);
    // Quiet summary frame: one flat soft fill, no border.
    egui::Frame::none()
        .fill(theme::bg_card())
        .stroke(Stroke::NONE)
        .rounding(theme::radius_surface())
        .inner_margin(egui::Margin::symmetric(8.0, 5.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if still_thinking {
                        "thinking…"
                    } else {
                        "thinking"
                    })
                    .size(9.5)
                    .color(if still_thinking {
                        theme::accent_soft()
                    } else {
                        theme::text_faint()
                    }),
                );
                ui.label(
                    RichText::new(format!("~{} tok", fmt_tokens(tokens)))
                        .size(9.0)
                        .monospace()
                        .color(theme::text_faint()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(if open { "hide" } else { "show" })
                                    .size(9.0)
                                    .monospace()
                                    .color(theme::text_faint()),
                            )
                            .frame(false),
                        )
                        .on_hover_text("show or hide the reasoning trace")
                        .clicked()
                    {
                        open = !open;
                    }
                    copy_action(
                        ui,
                        egui::Id::new(("chat-copy-thinking", index)),
                        &message.thinking,
                    );
                });
            });
            if open {
                ui.add_space(2.0);
                let mut area = egui::ScrollArea::vertical()
                    .id_salt(("chat-thinking-scroll", index))
                    .auto_shrink([false, true])
                    .max_height(180.0);
                if still_thinking {
                    area = area.stick_to_bottom(true);
                }
                area.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(message.thinking.trim())
                                .size(10.0)
                                .italics()
                                .color(theme::text_dim()),
                        )
                        .wrap(),
                    );
                });
            }
        });
    ui.data_mut(|data| data.insert_temp(id, open));
}

fn copy_action(ui: &mut egui::Ui, id: egui::Id, text: &str) {
    let copied_at: Option<f64> = ui.data(|data| data.get_temp(id));
    let now = ui.input(|input| input.time);
    let copied = copied_at.is_some_and(|at| now - at < 1.5);
    let color = if copied { theme::ok() } else { theme::text_faint() };
    let label = if copied { "copied" } else { "copy" };
    if ui
        .add(
            egui::Button::new(RichText::new(label).size(9.0).monospace().color(color)).frame(false),
        )
        .on_hover_text("copy this reply as markdown")
        .clicked()
    {
        ui.output_mut(|output| output.copied_text = text.to_string());
        ui.data_mut(|data| data.insert_temp(id, now));
        ui.ctx().request_repaint_after(Duration::from_millis(1600));
    }
}

fn meta_line(meta: &ReplyMeta) -> Option<String> {
    let mut parts = Vec::new();
    match (meta.prompt_tokens, meta.eval_tokens) {
        (Some(prompt), Some(eval)) => parts.push(format!("{prompt} → {eval} tok")),
        (Some(prompt), None) => parts.push(format!("{prompt} tok prompt")),
        _ => {}
    }
    if let Some(rate) = meta.tok_per_second {
        parts.push(format!("{rate:.1} tok/s"));
    } else if let Some(seconds) = meta.seconds {
        parts.push(format!("{seconds:.1} s"));
    }
    if let Some(thinking) = meta.thinking_tokens {
        parts.push(format!("~{} reasoning tok", fmt_tokens(thinking)));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_assistant_stays_closed_until_it_is_asked_for() {
        assert!(!ChatState::new().open, "the chat panel never opens by itself");
    }

    #[test]
    fn token_estimates_scale_with_length() {
        assert_eq!(estimate_tokens(""), 4);
        assert!(estimate_tokens(&"word ".repeat(40)) > estimate_tokens("short"));
        assert_eq!(fmt_tokens(999), "999");
        assert_eq!(fmt_tokens(8192), "8k");
        assert_eq!(fmt_tokens(32_768), "32k");
        assert_eq!(fmt_tokens(2052), "2.1k");
    }

    #[test]
    fn measured_context_covers_the_whole_prompt_plus_reply() {
        assert_eq!(measured_context(Some(100), Some(20), 4), Some((120, 4)));
        assert_eq!(measured_context(Some(100), None, 4), Some((100, 3)));
        assert_eq!(measured_context(None, None, 4), None);
    }

    #[test]
    fn unlimited_tokens_and_random_seed_are_omitted() {
        let options = ChatSettings::defaults(4096).to_options();
        assert_eq!(options.num_predict, None);
        assert_eq!(options.seed, None);
        assert_eq!(options.num_ctx, 4096);
        assert_eq!(options.think, None);
    }

    #[test]
    fn thinking_choices_map_to_request_values() {
        let mut settings = ChatSettings::defaults(4096);
        assert_eq!(settings.think.to_think(), None);
        settings.think = ThinkChoice::Off;
        assert_eq!(settings.to_options().think, Some(ollama::Think::Off));
        settings.think = ThinkChoice::On;
        assert_eq!(settings.to_options().think, Some(ollama::Think::On));
        settings.think = ThinkChoice::Level("high".to_string());
        assert_eq!(
            settings.to_options().think,
            Some(ollama::Think::Level("high".to_string()))
        );
        assert_eq!(settings.reasoning_budget, -1);
    }

    #[test]
    fn model_names_are_shortened_for_the_reply_header() {
        assert_eq!(short_model("lfm3:1.7b"), "lfm3:1.7b");
        assert_eq!(
            short_model("hf.co/some/long-model:latest"),
            "long-model:latest"
        );
    }
}

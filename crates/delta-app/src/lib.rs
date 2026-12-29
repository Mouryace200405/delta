//! Delta as a library, so the desktop binary and the Android entry point run
//! exactly the same app.
//!
//! The desktop binary (`src/main.rs`) keeps the Linux-specific bits; everything
//! the UI needs lives here.

mod app;
mod clipboard;
mod completion;
mod ligatures;
mod ligatures_data;
mod logo;
mod math;
mod mermaid;
mod ollama;
mod svg;
mod sync;
mod theme;
// Reading aloud runs the Kitten TTS model through ONNX Runtime, which has no
// phone build here; the phone keeps its own system speech and never loads it.
#[cfg(not(target_os = "android"))]
mod tts;
mod ui_blocks;
mod ui_calendar;
mod ui_chat;
mod ui_docs;
mod ui_editor;
mod ui_explorer;
mod ui_graph;
mod ui_image;
mod ui_journal;
mod ui_kanban;
mod ui_kit;
mod ui_markdown;
mod ui_mobile;
mod ui_notes;
mod ui_pickers;
mod ui_settings;
mod ui_sync;
mod ui_vaults;

use std::path::PathBuf;

/// Give the phone build its system clipboard reader (JNI lives in
/// `delta-android`, never here).
pub fn install_clipboard(get: fn() -> Option<String>) {
    clipboard::install(get);
}

/// Give the phone build its system clipboard writer (copy and cut).
pub fn install_clipboard_set(set: fn(&str) -> bool) {
    clipboard::install_set(set);
}

/// Give the phone build a reader for pictures on the system clipboard. It
/// returns the encoded image bytes of the copied picture (a content URI).
pub fn install_clipboard_picture(get: fn() -> Option<Vec<u8>>) {
    clipboard::install_picture(get);
}

/// The running app's context, so the phone shell can ask for a redraw when
/// the keyboard opens or closes.
static CONTEXT: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// Tell the phone shell how much of the window the system bars cover, in
/// points. The desktop never calls this and keeps its own spacing.
pub fn set_safe_insets(top: f32, bottom: f32) {
    let (was_top, was_bottom) = ui_mobile::safe_insets();
    // A fraction of a point is measuring noise; moving the layout for it makes
    // the whole page tremble.
    if (top - was_top).abs() < 0.5 && (bottom - was_bottom).abs() < 0.5 {
        return;
    }
    ui_mobile::set_safe_insets(top, bottom);
    repaint();
}

/// Tell the phone shell how much of the window the open keyboard covers.
pub fn set_keyboard_inset(height: f32) {
    let before = ui_mobile::keyboard();
    // Zero means closed. A few points of movement is the keyboard settling,
    // not a new state, and must not resize the page again.
    let height = if height < 20.0 { 0.0 } else { height };
    if (height - before).abs() < 8.0 && (height > 0.0) == (before > 0.0) {
        return;
    }
    ui_mobile::set_keyboard(height);
    repaint();
}

fn repaint() {
    if let Some(ctx) = CONTEXT.get() {
        ctx.request_repaint();
    }
}

/// The phone shell's inset reader. It runs on the UI thread, because the
/// window it measures belongs to that thread.
static INSETS: std::sync::OnceLock<fn() -> (f32, f32, f32)> = std::sync::OnceLock::new();

/// Give the phone build a way to measure the window again while it runs.
pub fn install_insets_poll(read: fn() -> (f32, f32, f32)) {
    let _ = INSETS.set(read);
}

/// Read the window insets again. The app calls this on a slow beat, so the
/// keyboard opening or closing is seen without a thread of its own.
pub fn poll_insets() {
    if let Some(read) = INSETS.get() {
        let (top, bottom, keyboard) = read();
        set_safe_insets(top, bottom);
        set_keyboard_inset(keyboard);
    }
}

/// Run Delta on the desktop with its usual vault.
pub fn run() -> eframe::Result<()> {
    run_with(None, None)
}

/// Run Delta, optionally with a pinned vault and an event-loop hook.
///
/// The hook is what an Android build needs: winit's Android backend wants the
/// activity handle before the event loop exists, and eframe hands us exactly
/// that builder. On the desktop both arguments are `None`.
pub fn run_with(
    vault: Option<PathBuf>,
    event_loop_builder: Option<eframe::EventLoopBuilderHook>,
) -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        // The app id is what KDE matches to delta.desktop, and through it to
        // the themed icon, for the task manager and the title bar.
        .with_app_id("delta")
        .with_title("Delta")
        .with_icon(logo::icon_data());

    // A phone screen is smaller than the desktop minimum, so only the desktop
    // asks for a starting size.
    if !cfg!(target_os = "android") {
        viewport = viewport
            .with_inner_size([1380.0, 900.0])
            .with_min_inner_size([1000.0, 680.0]);
    }

    let options = eframe::NativeOptions {
        viewport,
        event_loop_builder,
        ..Default::default()
    };

    eframe::run_native(
        "Delta",
        options,
        Box::new(move |cc| {
            let _ = CONTEXT.set(cc.egui_ctx.clone());
            if ui_mobile::active() {
                theme::install_compact(&cc.egui_ctx);
            } else {
                theme::install(&cc.egui_ctx);
            }
            Ok(Box::new(app::VaultApp::new_at(cc, vault)))
        }),
    )
}

//! The system clipboard.
//!
//! The desktop talks to it directly through arboard. arboard has no Android
//! backend, so the phone build installs its own reader and writer from the
//! Android entry point (see `delta-android`), keeping all JNI code out of this
//! crate.

use std::sync::OnceLock;

type Get = fn() -> Option<String>;
type Set = fn(&str) -> bool;

static GET: OnceLock<Get> = OnceLock::new();
static SET: OnceLock<Set> = OnceLock::new();

/// The Android entry point installs a JNI-backed clipboard reader here.
pub fn install(get: Get) {
    let _ = GET.set(get);
}

/// The Android entry point installs a JNI-backed clipboard writer here.
pub fn install_set(set: Set) {
    let _ = SET.set(set);
}

/// The clipboard's text, if it holds any.
pub fn get_text() -> Option<String> {
    #[cfg(not(target_os = "android"))]
    {
        let mut clipboard = arboard::Clipboard::new().ok()?;
        clipboard.get_text().ok()
    }
    #[cfg(target_os = "android")]
    {
        GET.get().and_then(|get| get())
    }
}

/// Put `text` on the clipboard. False when the system refused it.
pub fn set_text(text: &str) -> bool {
    #[cfg(not(target_os = "android"))]
    {
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(text.to_owned()))
            .is_ok()
    }
    #[cfg(target_os = "android")]
    {
        SET.get().is_some_and(|set| set(text))
    }
}

//! The system clipboard.
//!
//! The desktop talks to it directly through arboard. arboard has no Android
//! backend, so the phone build installs its own reader and writer from the
//! Android entry point (see `delta-android`), keeping all JNI code out of this
//! crate.

use std::sync::OnceLock;

type Get = fn() -> Option<String>;
type Set = fn(&str) -> bool;
type GetPicture = fn() -> Option<Vec<u8>>;

static GET: OnceLock<Get> = OnceLock::new();
static SET: OnceLock<Set> = OnceLock::new();
static GET_PICTURE: OnceLock<GetPicture> = OnceLock::new();

/// The Android entry point installs a JNI-backed clipboard reader here.
pub fn install(get: Get) {
    let _ = GET.set(get);
}

/// The Android entry point installs a JNI-backed clipboard writer here.
pub fn install_set(set: Set) {
    let _ = SET.set(set);
}

/// The Android entry point installs a JNI-backed picture reader here.
pub fn install_picture(get: GetPicture) {
    let _ = GET_PICTURE.set(get);
}

/// Encoded bytes (PNG, JPEG, ...) of a picture on the clipboard, when the
/// platform installs a reader. None on the desktop, which reads pixels
/// directly through arboard.
pub fn get_picture() -> Option<Vec<u8>> {
    GET_PICTURE.get().and_then(|get| get())
}

/// Raw bytes of a picture on the clipboard, whatever image format the source
/// app offered (PNG, JPEG, WebP, GIF, BMP, TIFF, SVG). On Wayland the MIME list
/// is read first and the first offered `image/*` type is fetched; arboard only
/// ever asks for PNG. Other desktops return `None` here and use arboard pixels.
pub fn get_image_bytes() -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    {
        use std::io::Read;
        use wl_clipboard_rs::paste::{get_contents, get_mime_types, ClipboardType, MimeType, Seat};
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return None;
        }
        let offered = get_mime_types(ClipboardType::Regular, Seat::Unspecified).ok()?;
        let preferred = [
            "image/png",
            "image/jpeg",
            "image/jpg",
            "image/webp",
            "image/gif",
            "image/bmp",
            "image/tiff",
            "image/svg+xml",
        ];
        let mime = preferred
            .iter()
            .find(|mime| offered.contains(**mime))
            .map(|mime| mime.to_string())
            .or_else(|| offered.iter().find(|mime| mime.starts_with("image/")).cloned())?;
        let (mut pipe, _) = get_contents(
            ClipboardType::Regular,
            Seat::Unspecified,
            MimeType::Specific(&mime),
        )
        .ok()?;
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).ok()?;
        if bytes.is_empty() {
            None
        } else {
            Some(bytes)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// HTML on the clipboard, when the source app copied an image as an `<img>`
/// tag instead of pixels.
#[cfg(not(target_os = "android"))]
pub fn get_html() -> Option<String> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    clipboard.get().html().ok().filter(|html| !html.is_empty())
}

/// Files copied in a file manager, as plain paths.
#[cfg(not(target_os = "android"))]
pub fn get_files() -> Vec<std::path::PathBuf> {
    arboard::Clipboard::new()
        .ok()
        .and_then(|mut clipboard| clipboard.get().file_list().ok())
        .unwrap_or_default()
}

#[cfg(target_os = "android")]
pub fn get_html() -> Option<String> {
    None
}

#[cfg(target_os = "android")]
pub fn get_files() -> Vec<std::path::PathBuf> {
    Vec::new()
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

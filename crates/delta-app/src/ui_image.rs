//! Images in notes: decode raster files and SVG, cache the GPU textures, and
//! copy dropped files into the vault's `assets/` folder.
//!
//! egui has no image loader of its own, so decoding happens here: `image` for
//! png/jpeg/gif/webp and `crate::svg` for vectors. Textures are cached by path
//! and modification time, so scrolling a note with pictures costs nothing after
//! the first frame.

use crate::svg;
use egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

/// Extensions we can decode and embed.
const EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp"];

/// Widest a picture is drawn before it is scaled down to the note width.
const MAX_HEIGHT: f32 = 520.0;
/// Raster pictures larger than this are scaled down once, on decode.
const MAX_DECODE: u32 = 2048;
/// SVG is rasterised at this width, then scaled by the GPU.
const SVG_WIDTH: f32 = 1400.0;

struct Entry {
    stamp: u64,
    natural: Vec2,
    texture: TextureHandle,
}

fn cache() -> &'static Mutex<HashMap<String, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Extensions the editor knows how to show.
pub fn embeddable(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// Draw an image file, fitted to `max_width`. False when it cannot be loaded.
pub fn show(ui: &mut egui::Ui, path: &Path, max_width: f32) -> bool {
    let Some((texture, natural)) = file_texture(ui.ctx(), path) else {
        return false;
    };
    draw(ui, &texture, natural, max_width);
    true
}

/// The texture for an image file, plus its pixel size.
pub fn file_picture(
    ctx: &egui::Context,
    path: &Path,
) -> Option<(TextureHandle, Vec2)> {
    file_texture(ctx, path)
}

/// The texture for an SVG document, rasterised at a width that stays sharp.
pub fn svg_picture(
    ctx: &egui::Context,
    source: &str,
    max_width: f32,
) -> Option<(TextureHandle, Vec2)> {
    let key = format!("svg:{:016x}", hash(source));
    let width = max_width.clamp(80.0, 900.0);

    if let Some(entry) = cache().lock().ok()?.get(&key) {
        return Some((entry.texture.clone(), entry.natural));
    }

    let image = svg::rasterize(source, width, MAX_HEIGHT)?;
    let natural = Vec2::new(image.size[0] as f32, image.size[1] as f32);
    let texture = ctx.load_texture(key.clone(), image, TextureOptions::LINEAR);
    cache().lock().ok()?.insert(
        key,
        Entry {
            stamp: 0,
            natural,
            texture: texture.clone(),
        },
    );
    Some((texture, natural))
}

/// Paint a texture inside `rect`, keeping its aspect ratio and centring it.
pub fn paint_fit(painter: &egui::Painter, rect: Rect, texture: &TextureHandle) {
    let natural = texture.size_vec2();
    if natural.x <= 0.0 || natural.y <= 0.0 || rect.width() <= 0.0 {
        return;
    }
    let scale = (rect.width() / natural.x).min(rect.height() / natural.y);
    let target = Rect::from_center_size(rect.center(), natural * scale);
    painter.image(
        texture.id(),
        target,
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// Draw an SVG document held in the note itself (a ```` ```svg ```` fence).
pub fn show_svg(ui: &mut egui::Ui, source: &str, max_width: f32) -> bool {
    let Some((texture, natural)) = svg_picture(ui.ctx(), source, max_width) else {
        return false;
    };
    draw(ui, &texture, natural, max_width.clamp(80.0, 900.0));
    true
}

fn draw(ui: &mut egui::Ui, texture: &TextureHandle, natural: Vec2, max_width: f32) {
    let width = natural.x.max(1.0);
    let target = width.min(max_width.max(40.0));
    let scale = target / width;
    let mut size = Vec2::new(target, natural.y * scale);
    if size.y > MAX_HEIGHT * 1.6 {
        let shrink = (MAX_HEIGHT * 1.6) / size.y;
        size *= shrink;
    }
    ui.add(egui::Image::new((texture.id(), size)).fit_to_exact_size(size));
}

fn file_texture(ctx: &egui::Context, path: &Path) -> Option<(TextureHandle, Vec2)> {
    let stamp = stamp(path)?;
    let key = path.display().to_string();

    if let Some(entry) = cache().lock().ok()?.get(&key) {
        if entry.stamp == stamp {
            return Some((entry.texture.clone(), entry.natural));
        }
    }

    let image = decode(path)?;
    let natural = Vec2::new(image.size[0] as f32, image.size[1] as f32);
    let texture = ctx.load_texture(key.clone(), image, TextureOptions::LINEAR);
    cache().lock().ok()?.insert(
        key,
        Entry {
            stamp,
            natural,
            texture: texture.clone(),
        },
    );
    Some((texture, natural))
}

fn stamp(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    Some(modified ^ meta.len())
}

fn decode(path: &Path) -> Option<ColorImage> {
    let is_svg = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
    if is_svg {
        let source = std::fs::read_to_string(path).ok()?;
        return svg::rasterize(&source, SVG_WIDTH, SVG_WIDTH);
    }

    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let decoded = reader.decode().ok()?;
    let mut rgba = decoded.to_rgba8();
    if rgba.width().max(rgba.height()) > MAX_DECODE {
        let scale = MAX_DECODE as f32 / rgba.width().max(rgba.height()) as f32;
        let width = ((rgba.width() as f32 * scale) as u32).max(1);
        let height = ((rgba.height() as f32 * scale) as u32).max(1);
        rgba = image::imageops::resize(&rgba, width, height, image::imageops::FilterType::Triangle);
    }
    Some(ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

/// Resolve a markdown image target: absolute, note-relative, or vault-relative.
pub fn resolve(base: Option<&Path>, target: &str) -> Option<PathBuf> {
    let cleaned = target
        .trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .split(['"', '\''])
        .next()
        .unwrap_or("")
        .trim();
    if cleaned.is_empty() || cleaned.starts_with("http://") || cleaned.starts_with("https://") {
        return None;
    }

    let relative = PathBuf::from(cleaned);
    if relative.is_absolute() {
        return relative.is_file().then_some(relative);
    }
    let mut directory = base;
    for _ in 0..4 {
        let current = directory?;
        let candidate = current.join(&relative);
        if candidate.is_file() {
            return Some(candidate);
        }
        directory = current.parent();
    }
    None
}

/// Copy a dropped file into `<vault>/assets` and return its vault-relative path.
pub fn import(root: &Path, source: &Path) -> Result<String, String> {
    let assets = root.join("assets");
    std::fs::create_dir_all(&assets).map_err(|err| format!("cannot create assets: {err}"))?;

    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| "that file has no name".to_string())?;
    let stem = source
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "image".to_string());
    let extension = source
        .extension()
        .map(|extension| extension.to_string_lossy().to_string())
        .unwrap_or_default();

    let mut candidate = assets.join(&name);
    let mut counter = 2;
    while candidate.exists() {
        let next = if extension.is_empty() {
            format!("{stem}-{counter}")
        } else {
            format!("{stem}-{counter}.{extension}")
        };
        candidate = assets.join(next);
        counter += 1;
    }

    std::fs::copy(source, &candidate).map_err(|err| format!("cannot copy {name}: {err}"))?;
    let file = candidate
        .file_name()
        .map(|file| file.to_string_lossy().to_string())
        .unwrap_or(name);
    Ok(format!("assets/{file}"))
}

/// RGBA pixels of a picture on the clipboard, for a screenshot or a copied
/// image that exists only as pixels. `None` when the clipboard has no picture.
#[cfg(not(target_os = "android"))]
pub fn clipboard_picture() -> Option<image::RgbaImage> {
    let mut clipboard = arboard::Clipboard::new().ok()?;
    let data = clipboard.get_image().ok()?;
    let expected = data.width.checked_mul(data.height)?.checked_mul(4)?;
    if data.width == 0 || data.height == 0 || data.bytes.len() < expected {
        return None;
    }
    image::RgbaImage::from_raw(
        data.width as u32,
        data.height as u32,
        data.bytes.into_owned(),
    )
}

/// Android has no desktop clipboard to read pixels from yet.
#[cfg(target_os = "android")]
pub fn clipboard_picture() -> Option<image::RgbaImage> {
    None
}

/// Local image files named by clipboard text: one plain path, or a `file://`
/// URI list as file managers copy it (one URI per line, often ending with a
/// newline and allowing `#` comment lines).
///
/// Empty when the text is not a list of pictures, so ordinary text pastes keep
/// going to the editor.
pub fn image_paths_in(text: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let candidate = match line.strip_prefix("file://") {
            Some(rest) => PathBuf::from(percent_decode(rest)),
            None => PathBuf::from(line.trim_matches(|ch| ch == '"' || ch == '\'')),
        };
        if !(candidate.is_file() && embeddable(&candidate)) {
            return Vec::new();
        }
        found.push(candidate);
    }
    found
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[index + 1..index + 3]) {
                if let Ok(value) = u8::from_str_radix(hex, 16) {
                    out.push(value);
                    index += 3;
                    continue;
                }
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Write a pasted picture into `<vault>/assets` and return its vault-relative
/// path, never overwriting an earlier paste.
pub fn save_pasted(root: &Path, picture: &image::RgbaImage) -> Result<String, String> {
    let assets = root.join("assets");
    std::fs::create_dir_all(&assets).map_err(|err| format!("cannot create assets: {err}"))?;

    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let mut candidate = assets.join(format!("pasted-{stamp}.png"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = assets.join(format!("pasted-{stamp}-{counter}.png"));
        counter += 1;
    }

    picture
        .save(&candidate)
        .map_err(|err| format!("cannot save pasted image: {err}"))?;
    let file = candidate
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "pasted.png".to_string());
    Ok(format!("assets/{file}"))
}

fn hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// True when `path` looks like something the editor can embed.
pub fn describe(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Talks to the real desktop clipboard, so it only runs when asked:
    /// `DISPLAY=:1 cargo test -p delta-app clipboard_smoke -- --ignored --nocapture`
    #[test]
    #[ignore]
    #[cfg(not(target_os = "android"))]
    fn clipboard_smoke() {
        let mut clipboard = arboard::Clipboard::new().expect("clipboard connection");
        let text = clipboard.get_text().unwrap_or_default();
        let image = clipboard.get_image();
        println!(
            "text {} bytes, image {:?}",
            text.len(),
            image.as_ref().map(|data| (data.width, data.height))
        );
    }

    #[test]
    fn clipboard_paths_to_images_are_recognised() {
        let dir = std::env::temp_dir().join(format!("delta-clip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let picture = dir.join("shot one.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
            .save(&picture)
            .expect("write png");
        std::fs::write(dir.join("notes.txt"), "hi").expect("write txt");

        let plain = picture.to_string_lossy().to_string();
        assert_eq!(image_paths_in(&plain), vec![picture.clone()]);

        let uri = format!("file://{}", plain.replace(" ", "%20"));
        assert_eq!(image_paths_in(&uri), vec![picture.clone()]);
        assert_eq!(
            image_paths_in(&format!("{uri}\r\n")),
            vec![picture.clone()],
            "a URI list ends with a newline"
        );
        assert_eq!(
            image_paths_in(&format!("#KDE\n{uri}\n")),
            vec![picture.clone()],
            "comment lines are skipped"
        );

        assert!(image_paths_in("just some words").is_empty());
        assert!(
            image_paths_in(&dir.join("notes.txt").to_string_lossy()).is_empty(),
            "only pictures are embedded"
        );
        assert!(
            image_paths_in(&format!("{uri}\n{}\n", dir.join("notes.txt").display())).is_empty(),
            "a list mixing in a non-image stays text"
        );

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn pasted_pictures_land_in_assets_without_overwriting() {
        let dir = std::env::temp_dir().join(format!("delta-paste-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp vault");
        let picture = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]));

        let first = save_pasted(&dir, &picture).expect("saved");
        let second = save_pasted(&dir, &picture).expect("saved twice");

        assert!(first.starts_with("assets/pasted-"), "{first}");
        assert_ne!(first, second, "a second paste keeps the first one");
        let decoded = image::open(dir.join(&first)).expect("readable png");
        assert_eq!((decoded.width(), decoded.height()), (3, 2));

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}

//! The real Android entry point.
//!
//! `android-activity` (pulled in by winit's `android-native-activity` feature)
//! calls `android_main` from `libmain.so`; everything else is the same app the
//! desktop runs.
//!
//! The JNI calls here are the two things Android needs that the desktop gets
//! from the OS: the system clipboard and the size of the status and navigation
//! bars. They stay in this crate so removing the folder removes them too.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

use jni::objects::{JObject, JString, JValue};
use jni::{jni_sig, jni_str, Env, JavaVM};
use winit::platform::android::activity::AndroidApp;

/// JavaVM and Activity handles, kept for the clipboard calls.
static VM: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ACTIVITY: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

/// Run `call` on this thread with the Java environment and the activity.
fn with_env<T>(
    call: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>,
) -> Option<T> {
    let vm_ptr = VM.load(Ordering::Relaxed);
    let activity_ptr = ACTIVITY.load(Ordering::Relaxed);
    if vm_ptr.is_null() || activity_ptr.is_null() {
        return None;
    }
    let vm = unsafe { JavaVM::from_raw(vm_ptr.cast()) };
    let out = vm.attach_current_thread(|env| {
        // One local frame per call. The insets are read several times a second,
        // and a local reference left behind would fill the local table and make
        // every later JNI call fail: the clipboard, and the window's own
        // keyboard calls. A frame frees them all when the call returns.
        env.with_local_frame(64, |env| {
            let activity = unsafe { JObject::from_raw(env, activity_ptr.cast()) };
            let result = call(env, &activity);
            // A failed Java call leaves its exception pending, and a pending
            // exception makes every later JNI call fail too.
            if env.exception_check() {
                env.exception_clear();
            }
            result
        })
    });
    out.ok()
}

/// The system clipboard's text, through `android.content.ClipboardManager`.
fn clipboard_get() -> Option<String> {
    with_env(|env, activity| {
        let service = env.new_string("clipboard")?;
        let manager = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(service.as_ref())],
            )?
            .l()?;
        if manager.is_null() {
            return Ok(None);
        }
        let clip = env
            .call_method(
                &manager,
                jni_str!("getPrimaryClip"),
                jni_sig!("()Landroid/content/ClipData;"),
                &[],
            )?
            .l()?;
        if clip.is_null() {
            // No primary clip: older systems still answer the plain-text
            // shortcut, which is what most copies leave behind.
            let text = env
                .call_method(
                    &manager,
                    jni_str!("getText"),
                    jni_sig!("()Ljava/lang/CharSequence;"),
                    &[],
                )?
                .l()?;
            if text.is_null() {
                return Ok(None);
            }
            let string = env
                .call_method(&text, jni_str!("toString"), jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            if string.is_null() {
                return Ok(None);
            }
            let string = unsafe { JString::from_raw(env, string.into_raw()) };
            let value: String = string.mutf8_chars(env)?.into();
            return Ok(Some(value));
        }
        let item = env
            .call_method(
                &clip,
                jni_str!("getItemAt"),
                jni_sig!("(I)Landroid/content/ClipData$Item;"),
                &[JValue::Int(0)],
            )?
            .l()?;
        if item.is_null() {
            return Ok(None);
        }
        let text = env
            .call_method(
                &item,
                jni_str!("coerceToText"),
                jni_sig!("(Landroid/content/Context;)Ljava/lang/CharSequence;"),
                &[JValue::Object(activity)],
            )?
            .l()?;
        if text.is_null() {
            return Ok(None);
        }
        let string = env
            .call_method(&text, jni_str!("toString"), jni_sig!("()Ljava/lang/String;"), &[])?
            .l()?;
        let string = unsafe { JString::from_raw(env, string.into_raw()) };
        let value: String = string.mutf8_chars(env)?.into();
        Ok(Some(value))
    })
    .flatten()
}

/// Put text on the system clipboard, through `ClipboardManager`.
fn clipboard_set(text: &str) -> bool {
    with_env(|env, activity| {
        let service = env.new_string("clipboard")?;
        let manager = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(service.as_ref())],
            )?
            .l()?;
        if manager.is_null() {
            return Ok(false);
        }
        let label = env.new_string("Delta")?;
        let value = env.new_string(text)?;
        // `ClipData` has no constructor that takes two strings, so build the
        // clip the way the system does: `ClipData.newPlainText(label, text)`.
        let clip = env
            .call_static_method(
                jni_str!("android/content/ClipData"),
                jni_str!("newPlainText"),
                jni_sig!(
                    "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"
                ),
                &[
                    JValue::Object(label.as_ref()),
                    JValue::Object(value.as_ref()),
                ],
            )?
            .l()?;
        env.call_method(
            &manager,
            jni_str!("setPrimaryClip"),
            jni_sig!("(Landroid/content/ClipData;)V"),
            &[JValue::Object(&clip)],
        )?;
        Ok(true)
    })
    .unwrap_or(false)
}

/// First `content://` or `file://` URI named in clipboard text or HTML.
fn uri_in_clip_text(text: &str) -> Option<String> {
    for scheme in ["content://", "file://"] {
        if let Some(start) = text.find(scheme) {
            let rest = &text[start..];
            let end = rest
                .find(|ch: char| {
                    matches!(ch, '"' | '\'' | ')' | '>' | '<' | ' ' | '\n' | '\r' | '\t')
                })
                .unwrap_or(rest.len());
            if end > scheme.len() {
                return Some(rest[..end].to_string());
            }
        }
    }
    None
}

/// Encoded bytes of a picture on the system clipboard. A copied picture on
/// Android is a content URI; read it through the ContentResolver and hand the
/// bytes to the app, which decodes them with the image crate. Apps that copy
/// an image as HTML or text that names its URI are read too. None when the
/// clip holds text only.
fn clipboard_picture_bytes() -> Option<Vec<u8>> {
    with_env(|env, activity| {
        let service = env.new_string("clipboard")?;
        let manager = env
            .call_method(
                activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(service.as_ref())],
            )?
            .l()?;
        if manager.is_null() {
            return Ok(None);
        }
        let clip = env
            .call_method(
                &manager,
                jni_str!("getPrimaryClip"),
                jni_sig!("()Landroid/content/ClipData;"),
                &[],
            )?
            .l()?;
        if clip.is_null() {
            return Ok(None);
        }
        let item = env
            .call_method(
                &clip,
                jni_str!("getItemAt"),
                jni_sig!("(I)Landroid/content/ClipData$Item;"),
                &[JValue::Int(0)],
            )?
            .l()?;
        if item.is_null() {
            return Ok(None);
        }
        let mut uri = env
            .call_method(
                &item,
                jni_str!("getUri"),
                jni_sig!("()Landroid/net/Uri;"),
                &[],
            )?
            .l()?;
        if uri.is_null() {
            // Some apps copy a picture only as HTML (`<img src="content://…">`)
            // or as text that names the URI. Read that URI instead.
            let mut text = env
                .call_method(
                    &item,
                    jni_str!("getHtmlText"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            if text.is_null() {
                text = env
                    .call_method(
                        &item,
                        jni_str!("getText"),
                        jni_sig!("()Ljava/lang/String;"),
                        &[],
                    )?
                    .l()?;
            }
            if !text.is_null() {
                let text = unsafe { JString::from_raw(env, text.into_raw()) };
                let text: String = text.mutf8_chars(env)?.into();
                if let Some(found) = uri_in_clip_text(&text) {
                    let found = env.new_string(found)?;
                    uri = env
                        .call_static_method(
                            jni_str!("android/net/Uri"),
                            jni_str!("parse"),
                            jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                            &[JValue::Object(found.as_ref())],
                        )?
                        .l()?;
                }
            }
        }
        if uri.is_null() {
            return Ok(None);
        }
        let resolver = env
            .call_method(
                activity,
                jni_str!("getContentResolver"),
                jni_sig!("()Landroid/content/ContentResolver;"),
                &[],
            )?
            .l()?;
        if resolver.is_null() {
            return Ok(None);
        }
        let stream = env
            .call_method(
                &resolver,
                jni_str!("openInputStream"),
                jni_sig!("(Landroid/net/Uri;)Ljava/io/InputStream;"),
                &[JValue::Object(&uri)],
            )?
            .l()?;
        if stream.is_null() {
            return Ok(None);
        }

        let buffer = env.new_byte_array(16 * 1024)?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let read = env
                .call_method(
                    &stream,
                    jni_str!("read"),
                    jni_sig!("([B)I"),
                    &[JValue::Object(buffer.as_ref())],
                )?
                .i()?;
            if read <= 0 {
                break;
            }
            let mut chunk = vec![0i8; read as usize];
            buffer.get_region(env, 0, &mut chunk)?;
            out.extend(chunk.into_iter().map(|byte| byte as u8));
            if out.len() > 64 * 1024 * 1024 {
                break;
            }
        }
        let _ = env.call_method(&stream, jni_str!("close"), jni_sig!("()V"), &[]);
        Ok(if out.is_empty() { None } else { Some(out) })
    })
    .flatten()
}

/// `android.view.WindowInsets.Type.ime()`: the bit that names the keyboard.
const IME: i32 = 8;

/// The tallest the window has been, in pixels. The keyboard shrinks the window
/// on some phones; this is the height to compare against.
static ROOT_BASELINE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// How much of the window the system bars and the open keyboard cover, in
/// points. `None` until the activity has laid its window out.
fn window_insets_points() -> Option<(f32, f32, f32)> {
    with_env(|env, activity| {
        let window = env
            .call_method(
                activity,
                jni_str!("getWindow"),
                jni_sig!("()Landroid/view/Window;"),
                &[],
            )?
            .l()?;
        let decor = env
            .call_method(
                &window,
                jni_str!("getDecorView"),
                jni_sig!("()Landroid/view/View;"),
                &[],
            )?
            .l()?;
        let insets = env
            .call_method(
                &decor,
                jni_str!("getRootWindowInsets"),
                jni_sig!("()Landroid/view/WindowInsets;"),
                &[],
            )?
            .l()?;
        if insets.is_null() {
            return Ok(None);
        }
        let top = env
            .call_method(
                &insets,
                jni_str!("getSystemWindowInsetTop"),
                jni_sig!("()I"),
                &[],
            )?
            .i()?;
        let bottom = env
            .call_method(
                &insets,
                jni_str!("getSystemWindowInsetBottom"),
                jni_sig!("()I"),
                &[],
            )?
            .i()?;

        // Insets are pixels; the UI works in points.
        let resources = env
            .call_method(
                activity,
                jni_str!("getResources"),
                jni_sig!("()Landroid/content/res/Resources;"),
                &[],
            )?
            .l()?;
        let metrics = env
            .call_method(
                &resources,
                jni_str!("getDisplayMetrics"),
                jni_sig!("()Landroid/util/DisplayMetrics;"),
                &[],
            )?
            .l()?;
        let density = env.get_field(&metrics, jni_str!("density"), jni_sig!("F"))?.f()?;
        let density = if density > 0.5 { density } else { 1.0 };

        // The keyboard does not always resize the window, so first measure it
        // as the part of the window that the visible frame leaves out.
        let rect = env.new_object(jni_str!("android/graphics/Rect"), jni_sig!("()V"), &[])?;
        env.call_method(
            &decor,
            jni_str!("getWindowVisibleDisplayFrame"),
            jni_sig!("(Landroid/graphics/Rect;)V"),
            &[JValue::Object(&rect)],
        )?;
        let visible_bottom = env.get_field(&rect, jni_str!("bottom"), jni_sig!("I"))?.i()?;
        let root = env
            .call_method(
                &decor,
                jni_str!("getRootView"),
                jni_sig!("()Landroid/view/View;"),
                &[],
            )?
            .l()?;
        let root_height = env
            .call_method(&root, jni_str!("getHeight"), jni_sig!("()I"), &[])?
            .i()?;
        let mut keyboard = (root_height - visible_bottom - bottom).max(0);

        // Android 11 and later report the keyboard exactly. Older systems
        // throw here, and keep the reading above. The exception must be cleared,
        // or every later JNI call on this thread fails, the clipboard with it.
        match env.call_method(
            &insets,
            jni_str!("getInsets"),
            jni_sig!("(I)Landroid/graphics/Insets;"),
            &[JValue::Int(IME)],
        ) {
            Ok(value) => {
                let ime = value.l()?;
                if !ime.is_null() {
                    let ime = env
                        .get_field(&ime, jni_str!("bottom"), jni_sig!("I"))?
                        .i()?
                        .max(0);
                    if ime > 0 {
                        keyboard = ime;
                    }
                }
            }
            Err(_) => {
                if env.exception_check() {
                    env.exception_clear();
                }
            }
        }

        // A window that the keyboard resized (adjustResize) already lost that
        // space. Take it off once, so the page is stopped above the keyboard
        // and not twice. The tallest window seen is the one without a keyboard.
        let baseline = ROOT_BASELINE
            .fetch_max(root_height, Ordering::Relaxed)
            .max(root_height);
        let resized = (baseline - root_height).max(0);
        let keyboard = (keyboard - resized).max(0);

        Ok(Some((
            top.max(0) as f32 / density,
            bottom.max(0) as f32 / density,
            keyboard as f32 / density,
        )))
    })
    .flatten()
}

/// The last insets that were measured, kept so a failed read does not move
/// the layout back to the defaults.
static LAST_INSETS: std::sync::Mutex<(f32, f32, f32)> = std::sync::Mutex::new((24.0, 20.0, 0.0));

/// The app's inset reader: measure, remember, and hand back the last value.
fn read_insets() -> (f32, f32, f32) {
    let mut last = LAST_INSETS.lock().unwrap_or_else(|err| err.into_inner());
    if let Some(found) = window_insets_points() {
        *last = found;
    }
    *last
}

/// The entry point the Android runtime calls.
///
/// Nothing returns from here until the activity is destroyed.
#[no_mangle]
pub fn android_main(app: AndroidApp) {
    let Some(data) = app.internal_data_path().map(|path| path.to_path_buf()) else {
        eprintln!("Delta has no writable data directory to open a vault in");
        return;
    };

    // The app keeps its settings under XDG_CONFIG_HOME (or HOME) on the
    // desktop; on Android both point into the app's private directory.
    std::env::set_var("XDG_CONFIG_HOME", data.join("config"));
    std::env::set_var("HOME", &data);

    // No vault is pinned here: the first start shows the welcome page, where
    // the user opens an existing folder or creates a vault. The last vault
    // used is remembered in the app's config folder, and opens next time.

    // The system clipboard and the window's safe areas both need the activity.
    VM.store(app.vm_as_ptr(), Ordering::Relaxed);
    ACTIVITY.store(app.activity_as_ptr(), Ordering::Relaxed);
    delta_app::install_clipboard(clipboard_get);
    delta_app::install_clipboard_set(clipboard_set);
    delta_app::install_clipboard_picture(clipboard_picture_bytes);

    // The insets only appear once the window has been laid out; give it a
    // moment rather than guessing at the status bar height. A zero reading
    // means the system bars sit outside the app window, so the built-in
    // spacing is kept.
    for _ in 0..50 {
        if let Some((top, bottom, keyboard)) = window_insets_points() {
            if top > 0.0 || bottom > 0.0 {
                delta_app::set_safe_insets(top, bottom);
                delta_app::set_keyboard_inset(keyboard);
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // The keyboard opens and closes while the app runs, and it does not always
    // resize the window. The app asks for the insets again on a slow beat, so
    // the page can stop above the keyboard and the caret stays in view.
    delta_app::install_insets_poll(read_insets);

    // winit's Android backend needs the activity handle before the event loop
    // is built; eframe exposes that builder as a hook.
    let activity = app.clone();
    let hook: eframe::EventLoopBuilderHook = Box::new(move |builder| {
        use winit::platform::android::EventLoopBuilderExtAndroid;
        builder.with_android_app(activity.clone());
    });

    if let Err(err) = delta_app::run_with(None, Some(hook)) {
        eprintln!("Delta could not start: {err}");
    }
}

# Delta (beta)

Delta is a notes app for your own folder. You write Markdown notes and journal
pages, and the app shows how they link to each other. It runs on Linux and on
Android.

**Status: beta.** The app works well, but it can still change. Save your notes
in a folder you can copy.

## What you can do

- Write notes in Markdown, with a formatting bar and a preview.
- Keep a daily journal.
- See the links between your notes in a graph.
- Use boards, tables and check lists.
- Paste and edit images in a note.
- Sync your vault with a git remote.
- On Android: tap to type, hold to select, drag to scroll, and use the
  Cut/Copy/Paste popup.

## Download

Go to [Releases](https://github.com/Mouryace200405/delta/releases).

- `delta.apk` — install it on an Android phone (arm64).
- `Delta-0.2.0-x86_64.AppImage` — run it on a Linux desktop:
  `chmod +x Delta-0.2.0-x86_64.AppImage && ./Delta-0.2.0-x86_64.AppImage`

## Build from source

You need Rust 1.85 or newer.

```sh
# Desktop app
cargo build --release -p delta-app

# Tests
cargo test -p delta-app -p delta-core

# AppImage
packaging/appimage.sh

# App icons for desktop and Android (from assets/logo.svg)
packaging/icons.sh
```

To build the APK, see [crates/delta-android/README.md](crates/delta-android/README.md).
It lists the Android SDK and NDK setup, and the `cargo apk build --release`
command.

## Layout

```
crates/delta-core     data model, notes, journal, graph, vault on disk
crates/delta-app      egui user interface, desktop binary
crates/delta-android  Android entry point and JNI helpers (clipboard, insets)
packaging             AppImage script, desktop entry, installer
```

## Old version

The earlier Electron version of Delta is on the `legacy-electron` branch. It
is no longer developed.

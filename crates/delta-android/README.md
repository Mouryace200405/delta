# Delta for Android

This crate is the only Android-specific code in the repository. The desktop
binary (`crates/delta-app/src/main.rs`) and this crate both call the same
`delta_app::run_with(..)` from `crates/delta-app/src/lib.rs`.

Deleting the Android build is two steps:

1. `rm -rf crates/delta-android`
2. remove `"crates/delta-android"` from `members` in the root `Cargo.toml`

Nothing in `delta-app`/`delta-core` references it, so the desktop app is
unaffected (the two `cfg(target_os = "android")` branches in `delta-app` just
stay dormant).

## What it does

`android_main` takes the activity handle, points `HOME`/`XDG_CONFIG_HOME` and
the vault at the app's private data directory (`…/files/vault`, created and
seeded with the demo notes on first launch), and hands the activity to winit
through eframe's `event_loop_builder` hook. That is the only Android wiring
required by eframe 0.29.

## Building the APK

Android builds need the Android SDK + NDK and cargo-apk. This is a one-time
setup:

```sh
# 1. Java 17+ is required by the SDK tools.
sudo apt install openjdk-17-jdk        # or your distro's equivalent

# 2. Android command-line tools (or install Android Studio and use its SDK
#    Manager to add "Android SDK Command-line Tools" and an NDK).
export ANDROID_HOME="$HOME/android-sdk"
mkdir -p "$ANDROID_HOME/cmdline-tools"
curl -fLo /tmp/cmdline-tools.zip \
  https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip
unzip -q /tmp/cmdline-tools.zip -d "$ANDROID_HOME/cmdline-tools"
mv "$ANDROID_HOME/cmdline-tools/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"

# 3. Packages: accept the licences first, then install.
yes | "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --licenses
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" \
  "platform-tools" "platforms;android-34" "build-tools;34.0.0" "ndk;26.3.11579264"
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/26.3.11579264"

# 4. Rust side.
rustup target add aarch64-linux-android
cargo install cargo-apk --locked
```

A `--release` build is signed, so it needs a keystore in
`[package.metadata.android.signing.release]` (see `Cargo.toml`). The current one
is a self-signed test key, created once with:

```sh
keytool -genkeypair -v -keystore ~/.android/delta-release.keystore -storetype PKCS12 \
  -alias delta -keyalg RSA -keysize 2048 -validity 10000 \
  -storepass deltatest -keypass deltatest -dname "CN=Delta, O=Delta, C=US"
```

Nothing here is a Play Store key: it only exists so the build produces an
installable APK, and reusing it lets a new build upgrade the installed app in
place.

Then, from the repository root:

```sh
cd crates/delta-android
cargo apk build --release
```

The APK is written to the workspace target directory:

```
target/release/apk/delta.apk
```

Install and run it on a connected phone (USB debugging on) or an emulator:

```sh
adb install -r ../../target/release/apk/delta.apk
# or build, install and start in one step:
cargo apk run --release
```

`cargo apk dev`/`cargo apk run` without `--release` produce a debug APK at
`target/debug/apk/delta.apk`. The package name is `dev.delta.app` (see
`[package.metadata.android]` in `Cargo.toml`); cargo-apk generates the manifest
from that metadata, so there is no Gradle project to maintain.

## Checking the port without an SDK

Type-checking does not need the NDK, only the Rust target:

```sh
rustup target add aarch64-linux-android
cargo check -p delta-android --target aarch64-linux-android
```

## Current limits on a phone

- The layout is the desktop one, so it is cramped on a narrow screen. There is
  no touch-specific layout yet (egui receives taps as pointer clicks).
- Clipboard *image* paste is disabled on Android: `arboard` has no Android
  backend, so `delta-app` only pulls it in for non-Android targets.
- The git sync feature cannot work unless a `git` binary is available in the
  app's environment.

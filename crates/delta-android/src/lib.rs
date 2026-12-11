//! Android entry point for Delta.
//!
//! This crate is the only Android-specific code in the repository. Deleting the
//! folder and its line in the root `Cargo.toml` members leaves the desktop app
//! exactly as it is.
//!
//! On every platform except Android the crate is empty, so building the
//! workspace on Linux behaves as before.

#[cfg(target_os = "android")]
mod entry;

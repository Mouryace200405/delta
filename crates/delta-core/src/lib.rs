//! Headless core of the vault app: on-disk layout, markdown notes, the
//! three-segment daily journal and the calendar event store.
//!
//! The core knows nothing about egui. Everything here is plain files:
//! notes are `.md`, journals are `.md` per day, events are a small JSON file.

pub mod calendar;
pub mod demo;
pub mod explorer;
pub mod graph;
pub mod journal;
pub mod model;
pub mod notes;
pub mod vault;

pub use calendar::{Event, EventColor, EventStore};
pub use model::{Journal, MorningItem, Priority, Status, Todo};
pub use notes::{NoteEntry, SearchHit};
pub use vault::{JournalSave, Vault, VaultConfig};

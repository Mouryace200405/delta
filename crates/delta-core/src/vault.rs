//! Vault discovery, layout, config and file IO.

use crate::calendar::EventStore;
use crate::journal;
use crate::model::Journal;
use crate::notes::NoteEntry;
use anyhow::{Context, Result};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const NOTES_DIR: &str = "notes";
pub const JOURNAL_DIR: &str = "journal";
pub const CALENDAR_DIR: &str = "calendar";
pub const CONFIG_FILE: &str = ".vault.toml";
pub const EVENTS_FILE: &str = "events.json";

const DEFAULT_MORNING: &[&str] = &[
    "Set the day's three priorities",
    "One sentence I want to be true tonight",
    "Desk clear, water filled, phone away",
];

/// `vault/.vault.toml`
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VaultConfig {
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_morning")]
    pub morning: Vec<String>,
    #[serde(default)]
    pub default_priority: crate::model::Priority,
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            name: "Vault".to_string(),
            morning: default_morning(),
            default_priority: Default::default(),
        }
    }
}

fn default_morning() -> Vec<String> {
    DEFAULT_MORNING.iter().map(|s| s.to_string()).collect()
}

impl VaultConfig {
    fn for_root(root: &Path) -> Self {
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "Vault".to_string());
        Self {
            name,
            ..Default::default()
        }
    }
}

/// Outcome of persisting a journal day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JournalSave {
    /// The day had content and was written to this file.
    Written(PathBuf),
    /// The day became empty and its file was removed.
    Removed(PathBuf),
    /// Nothing to write and nothing on disk: the day still does not exist.
    Skipped,
}

impl JournalSave {
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            JournalSave::Written(path) | JournalSave::Removed(path) => Some(path),
            JournalSave::Skipped => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Vault {
    root: PathBuf,
    config: VaultConfig,
}

impl Vault {
    /// Open (or create) a vault at `root`. Missing folders and config are created.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)
            .with_context(|| format!("creating vault folder {}", root.display()))?;
        for dir in [NOTES_DIR, JOURNAL_DIR, CALENDAR_DIR] {
            fs::create_dir_all(root.join(dir))
                .with_context(|| format!("creating {}/{dir}", root.display()))?;
        }

        let config_path = root.join(CONFIG_FILE);
        let config = if config_path.exists() {
            let text = fs::read_to_string(&config_path)
                .with_context(|| format!("reading {}", config_path.display()))?;
            toml::from_str(&text).with_context(|| format!("parsing {}", config_path.display()))?
        } else {
            let config = VaultConfig::for_root(&root);
            let text = toml::to_string_pretty(&config).context("serialising vault config")?;
            write_atomic(&config_path, &text)?;
            config
        };

        Ok(Self { root, config })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config(&self) -> &VaultConfig {
        &self.config
    }

    pub fn name(&self) -> &str {
        &self.config.name
    }

    pub fn notes_dir(&self) -> PathBuf {
        self.root.join(NOTES_DIR)
    }

    pub fn journal_dir(&self) -> PathBuf {
        self.root.join(JOURNAL_DIR)
    }

    pub fn calendar_dir(&self) -> PathBuf {
        self.root.join(CALENDAR_DIR)
    }

    pub fn events_path(&self) -> PathBuf {
        self.calendar_dir().join(EVENTS_FILE)
    }

    pub fn journal_path(&self, date: NaiveDate) -> PathBuf {
        self.journal_dir().join(format!("{}.md", date.format("%Y-%m-%d")))
    }

    pub fn has_journal(&self, date: NaiveDate) -> bool {
        self.journal_path(date).exists()
    }

    /// Read a day, or a fresh empty day when nothing was written yet.
    pub fn read_journal(&self, date: NaiveDate) -> Result<Journal> {
        let path = self.journal_path(date);
        if !path.exists() {
            return Ok(Journal::new(date));
        }
        let text = fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        Ok(journal::parse(date, &text))
    }

    /// Write the day, or remove it when it has no content left.
    pub fn save_journal(&self, day: &Journal) -> Result<JournalSave> {
        let path = self.journal_path(day.date);

        if day.is_empty() {
            if path.exists() {
                fs::remove_file(&path)
                    .with_context(|| format!("removing empty journal {}", path.display()))?;
                return Ok(JournalSave::Removed(path));
            }
            return Ok(JournalSave::Skipped);
        }

        let mut pruned = day.clone();
        pruned.prune_blank_todos();
        write_atomic(&path, &journal::to_markdown(&pruned))?;
        Ok(JournalSave::Written(path))
    }

    /// Dates that actually have a journal file, newest first.
    pub fn journal_days(&self) -> Result<Vec<NaiveDate>> {
        let mut days = Vec::new();
        let dir = self.journal_dir();
        if !dir.exists() {
            return Ok(days);
        }
        for entry in fs::read_dir(&dir)
            .with_context(|| format!("listing {}", dir.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("md") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if let Ok(date) = NaiveDate::parse_from_str(stem, "%Y-%m-%d") {
                days.push(date);
            }
        }
        days.sort_unstable_by(|a, b| b.cmp(a));
        Ok(days)
    }

    /// All note entries below `notes/`, folders first, alphabetically.
    pub fn note_tree(&self) -> Result<Vec<NoteEntry>> {
        crate::notes::list_notes(self)
    }

    pub fn load_events(&self) -> Result<EventStore> {
        EventStore::load(&self.events_path())
    }

    pub fn save_events(&self, store: &EventStore) -> Result<()> {
        store.save(&self.events_path())
    }
}

/// Write to a temp file next to the target, then rename, so a crash can never
/// leave a half-written note or journal behind.
pub fn write_atomic(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let tmp = path.with_extension("tmp-write");
    fs::write(&tmp, content).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("moving into {}", path.display()))?;
    Ok(())
}

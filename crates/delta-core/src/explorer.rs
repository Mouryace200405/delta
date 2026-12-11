//! One tree over the whole vault: the markdown notes folder plus the journal
//! folder grouped by year and month.
//!
//! The UI only renders what this returns, so the shape (labels, depth, stable
//! keys for expansion state) is testable without a window.

use crate::notes::list_notes;
use crate::vault::Vault;
use anyhow::Result;
use chrono::{Datelike, Local, NaiveDate};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeKind {
    Folder,
    Note(PathBuf),
    Journal(NaiveDate),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEntry {
    pub label: String,
    pub depth: usize,
    pub kind: TreeKind,
    /// Stable key, used for expansion state and rebuild comparisons.
    pub key: String,
    /// Number of documents below a folder row.
    pub count: usize,
}

impl TreeEntry {
    pub fn is_folder(&self) -> bool {
        matches!(self.kind, TreeKind::Folder)
    }
}

/// Build the full tree: `Notes/...` then `Journal/YYYY/Month/Days`.
pub fn tree(vault: &Vault) -> Result<Vec<TreeEntry>> {
    let mut entries = Vec::new();

    // ---- notes ------------------------------------------------------------
    entries.push(TreeEntry {
        label: "Notes".to_string(),
        depth: 0,
        kind: TreeKind::Folder,
        key: "notes".to_string(),
        count: 0,
    });

    let mut note_count = 0usize;
    let notes = list_notes(vault)?;
    for entry in &notes {
        if entry.is_dir {
            continue;
        }
        note_count += 1;
    }

    for entry in notes {
        let depth = entry.depth + 1;
        if entry.is_dir {
            entries.push(TreeEntry {
                label: entry.title().to_string(),
                depth,
                kind: TreeKind::Folder,
                key: format!("notes/{}", entry.rel.display()),
                count: 0,
            });
        } else {
            entries.push(TreeEntry {
                label: entry.title().to_string(),
                depth,
                kind: TreeKind::Note(entry.rel.clone()),
                key: format!("notes/{}", entry.rel.display()),
                count: 0,
            });
        }
    }
    entries[0].count = note_count;

    // ---- journal ----------------------------------------------------------
    let mut days = vault.journal_days()?;
    // Today always has a door in the tree, even before the first word. A blank
    // day writes no file, and without this the day you are living in is the
    // one day the journal folder cannot show.
    let today = Local::now().date_naive();
    if !days.contains(&today) {
        days.push(today);
    }
    days.sort_unstable_by(|a, b| b.cmp(a));

    entries.push(TreeEntry {
        label: "Journal".to_string(),
        depth: 0,
        kind: TreeKind::Folder,
        key: "journal".to_string(),
        count: days.len(),
    });

    // (year, month) -> days, both newest first.
    let mut months: BTreeMap<(i32, u32), Vec<NaiveDate>> = BTreeMap::new();
    for day in &days {
        months
            .entry((day.year(), day.month()))
            .or_default()
            .push(*day);
    }

    let years: Vec<i32> = {
        let mut years: Vec<i32> = months.keys().map(|(year, _)| *year).collect();
        years.sort_unstable_by(|a, b| b.cmp(a));
        years.dedup();
        years
    };

    for year in years {
        let year_days: usize = days.iter().filter(|day| day.year() == year).count();
        entries.push(TreeEntry {
            label: year.to_string(),
            depth: 1,
            kind: TreeKind::Folder,
            key: format!("journal/{year}"),
            count: year_days,
        });

        let mut year_months: Vec<u32> = months
            .keys()
            .filter(|(month_year, _)| *month_year == year)
            .map(|(_, month)| *month)
            .collect();
        year_months.sort_unstable_by(|a, b| b.cmp(a));

        for month in year_months {
            let Some(month_days) = months.get(&(year, month)) else {
                continue;
            };
            entries.push(TreeEntry {
                label: month_name(month).to_string(),
                depth: 2,
                kind: TreeKind::Folder,
                key: format!("journal/{year}/{month:02}"),
                count: month_days.len(),
            });

            for day in month_days {
                entries.push(TreeEntry {
                    label: format!("{}  {}", day.format("%d"), day.format("%a")),
                    depth: 3,
                    kind: TreeKind::Journal(*day),
                    key: format!("journal/{}", day.format("%Y-%m-%d")),
                    count: 0,
                });
            }
        }
    }

    Ok(entries)
}

pub fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

/// Keys that should start expanded: both roots plus the current month.
pub fn default_expanded(entries: &[TreeEntry]) -> Vec<String> {
    let today = chrono::Local::now().date_naive();
    let mut open = vec!["notes".to_string(), "journal".to_string()];
    open.push(format!("journal/{}", today.year()));
    open.push(format!("journal/{}/{:02}", today.year(), today.month()));

    for entry in entries {
        if entry.is_folder() && matches!(entry.kind, TreeKind::Folder) && entry.depth == 1 {
            // Notes sub-folders are open by default: they hold few files.
            if entry.key.starts_with("notes/") {
                open.push(entry.key.clone());
            }
        }
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{create_note, write_note};

    fn vault_with_content() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        create_note(&vault, "Inbox", "x").unwrap();
        write_note(&vault, "Projects/Alpha.md", "x").unwrap();
        write_note(&vault, "Projects/Beta.md", "x").unwrap();

        let mut day = crate::model::Journal::new(NaiveDate::from_ymd_opt(2026, 11, 22).unwrap());
        day.body = "seen".into();
        vault.save_journal(&day).unwrap();
        let mut older = crate::model::Journal::new(NaiveDate::from_ymd_opt(2026, 10, 3).unwrap());
        older.body = "older".into();
        vault.save_journal(&older).unwrap();

        (dir, vault)
    }

    #[test]
    fn includes_notes_folders_and_files() {
        let (_dir, vault) = vault_with_content();
        let entries = tree(&vault).unwrap();

        let notes_root = &entries[0];
        assert_eq!(notes_root.label, "Notes");
        assert_eq!(notes_root.depth, 0);
        assert_eq!(notes_root.count, 3);

        let projects = entries
            .iter()
            .find(|entry| entry.key == "notes/Projects")
            .unwrap();
        assert!(projects.is_folder());
        assert_eq!(projects.depth, 1);

        let beta = entries
            .iter()
            .find(|entry| entry.label == "Beta")
            .unwrap();
        assert_eq!(beta.depth, 2);
        assert!(matches!(beta.kind, TreeKind::Note(_)));
    }

    #[test]
    fn journal_is_grouped_by_year_and_month_newest_first() {
        let (_dir, vault) = vault_with_content();
        let entries = tree(&vault).unwrap();

        // The two written days, plus today's door, which exists before its
        // file does.
        let today = Local::now().date_naive();
        let written = [
            NaiveDate::from_ymd_opt(2026, 11, 22).unwrap(),
            NaiveDate::from_ymd_opt(2026, 10, 3).unwrap(),
        ];
        let extra = usize::from(!written.contains(&today));

        let journal_root = entries.iter().find(|entry| entry.label == "Journal").unwrap();
        assert_eq!((journal_root.depth, journal_root.count), (0, 2 + extra));

        let year = entries
            .iter()
            .find(|entry| entry.key == "journal/2026")
            .unwrap();
        assert_eq!(year.label, "2026");
        assert_eq!(year.depth, 1);
        assert_eq!(year.count, 2 + extra);

        let november = entries
            .iter()
            .find(|entry| entry.key == "journal/2026/11")
            .unwrap();
        assert_eq!(november.label, "November");
        assert_eq!(november.depth, 2);
        assert_eq!(november.count, 1);

        let day = entries
            .iter()
            .find(|entry| entry.key == "journal/2026-11-22")
            .unwrap();
        assert_eq!(day.depth, 3);
        assert_eq!(day.label, "22  Sun");
        assert!(matches!(day.kind, TreeKind::Journal(d) if d == NaiveDate::from_ymd_opt(2026, 11, 22).unwrap()));

        // November comes before October.
        let november_index = entries
            .iter()
            .position(|entry| entry.key == "journal/2026/11")
            .unwrap();
        let october_index = entries
            .iter()
            .position(|entry| entry.key == "journal/2026/10")
            .unwrap();
        assert!(november_index < october_index);
    }

    #[test]
    fn empty_vault_still_has_both_roots() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let entries = tree(&vault).unwrap();
        assert_eq!(entries[0].key, "notes");
        assert_eq!(entries[0].count, 0);
        assert_eq!(entries[1].key, "journal");
        assert_eq!(entries[1].count, 1, "today is always a journal day");
    }

    #[test]
    fn today_is_in_the_tree_before_its_file_exists() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let today = Local::now().date_naive();
        assert!(!vault.journal_path(today).exists(), "a blank day has no file");

        let entries = tree(&vault).unwrap();
        let entry = entries
            .iter()
            .find(|entry| entry.key == format!("journal/{today}"))
            .expect("today is listed");
        assert_eq!(entry.depth, 3);
        assert!(matches!(entry.kind, TreeKind::Journal(day) if day == today));
    }
}

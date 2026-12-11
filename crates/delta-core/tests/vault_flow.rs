use chrono::{NaiveDate, NaiveTime};
use tempfile::tempdir;
use delta_core::notes;
use delta_core::{Event, Journal, JournalSave, MorningItem, Priority, Todo, Vault};

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 23).unwrap()
}

fn at(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).unwrap()
}

#[test]
fn open_creates_the_layout_and_keeps_config_on_reopen() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("MyVault");

    let vault = Vault::open(&root).unwrap();
    assert!(root.join("notes").is_dir());
    assert!(root.join("journal").is_dir());
    assert!(root.join("calendar").is_dir());
    assert!(root.join(".vault.toml").is_file());
    assert_eq!(vault.name(), "MyVault");
    assert!(!vault.config().morning.is_empty());

    let reopened = Vault::open(&root).unwrap();
    assert_eq!(reopened.config().morning, vault.config().morning);
}

#[test]
fn notes_and_folders_can_be_created_at_the_notes_root() {
    let dir = tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();

    let note = notes::create_note_in(&vault, "", "Untitled", "# Untitled\n\n")
        .expect("a note at the root");
    assert_eq!(note, std::path::PathBuf::from("Untitled.md"));
    assert!(vault.notes_dir().join(&note).is_file());

    let second = notes::create_note_in(&vault, "", "Untitled", "# Untitled\n\n")
        .expect("a second note at the root");
    assert_eq!(second, std::path::PathBuf::from("Untitled 2.md"));

    let folder = notes::create_folder_in(&vault, "", "Ideas").expect("a folder at the root");
    assert_eq!(folder, std::path::PathBuf::from("Ideas"));
    assert!(vault.notes_dir().join(&folder).is_dir());

    let nested = notes::create_note_in(&vault, "Ideas", "Plan", "# Plan\n\n")
        .expect("a note inside that folder");
    assert_eq!(nested, std::path::PathBuf::from("Ideas/Plan.md"));
    assert!(vault.notes_dir().join(&nested).is_file());
}

#[test]
fn empty_day_never_becomes_a_file_and_is_removed_when_cleared() {
    let dir = tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();

    let empty = Journal::new(day());
    assert!(!vault.has_journal(day()));
    assert_eq!(vault.save_journal(&empty).unwrap(), JournalSave::Skipped);
    assert!(!vault.has_journal(day()));

    let mut written = Journal::new(day());
    written.body = "A first thought.".to_string();
    assert!(matches!(
        vault.save_journal(&written).unwrap(),
        JournalSave::Written(_)
    ));
    assert!(vault.has_journal(day()));
    assert_eq!(vault.journal_days().unwrap(), vec![day()]);

    let cleared = Journal::new(day());
    assert!(matches!(
        vault.save_journal(&cleared).unwrap(),
        JournalSave::Removed(_)
    ));
    assert!(!vault.has_journal(day()));
    assert!(vault.journal_days().unwrap().is_empty());
}

#[test]
fn adopted_morning_step_persists_until_removed() {
    let dir = tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();

    // The template is a suggestion list; clicking one copies it into the day.
    let mut journal = Journal::new(day());
    let step = vault.config().morning[0].clone();
    journal.morning.push(MorningItem::new(step.clone(), false));
    assert!(matches!(
        vault.save_journal(&journal).unwrap(),
        JournalSave::Written(_)
    ));

    let read_back = vault.read_journal(day()).unwrap();
    assert_eq!(read_back.morning.len(), 1);
    assert_eq!(read_back.morning[0].text, step);
    assert!(!read_back.morning[0].done);

    // Removing it again returns the day to "not written".
    let cleared = Journal::new(day());
    assert!(matches!(
        vault.save_journal(&cleared).unwrap(),
        JournalSave::Removed(_)
    ));
    assert!(!vault.has_journal(day()));
}

#[test]
fn todos_with_time_and_priority_survive_a_file_round_trip() {
    let dir = tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();

    let mut journal = Journal::new(day());
    journal
        .todos
        .push(Todo::new("Deep work").with_time(at(14, 0)).with_priority(Priority::P1));
    journal.todos.push(Todo::new("Walk"));
    vault.save_journal(&journal).unwrap();

    let loaded = vault.read_journal(day()).unwrap();
    assert_eq!(loaded.todos.len(), 2);
    assert_eq!(loaded.todos[0].time, Some(at(14, 0)));
    assert_eq!(loaded.todos[0].priority, Priority::P1);
    assert_eq!(loaded.todos[1].text, "Walk");
    assert_eq!(loaded.todos[1].priority, Priority::P2);
}

#[test]
fn notes_create_rename_search_and_reject_escapes() {
    let dir = tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();

    let first = notes::create_note(&vault, "Ideas", "# Ideas\n\nA seed of a thought.").unwrap();
    assert_eq!(first, std::path::PathBuf::from("Ideas.md"));

    let second = notes::create_note(&vault, "Ideas", "second").unwrap();
    assert_eq!(second, std::path::PathBuf::from("Ideas 2.md"));

    let body = notes::read_note(&vault, &first).unwrap();
    assert!(body.contains("A seed of a thought."));

    let renamed = notes::rename_note(&vault, &first, "Big ideas.md").unwrap();
    assert_eq!(renamed, std::path::PathBuf::from("Big ideas.md"));
    assert!(!vault.notes_dir().join("Ideas.md").exists());

    let hits = notes::search_notes(&vault, "seed", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Big ideas");

    notes::delete_note(&vault, &renamed).unwrap();
    assert!(!vault.notes_dir().join("Big ideas.md").exists());

    let escape = notes::write_note(&vault, "../outside.md", "nope");
    assert!(escape.is_err());
}

#[test]
fn events_persist_through_the_vault() {
    let dir = tempdir().unwrap();
    let vault = Vault::open(dir.path()).unwrap();

    let mut store = vault.load_events().unwrap();
    assert!(store.events.is_empty());

    let mut event = Event::new("Focus block", day(), at(10, 0), Some(at(12, 0)));
    event.notes = "Phone away".to_string();
    let id = store.add(event);
    vault.save_events(&store).unwrap();

    let loaded = vault.load_events().unwrap();
    assert_eq!(loaded.events.len(), 1);
    assert_eq!(loaded.get(&id).unwrap().title, "Focus block");
    assert_eq!(loaded.by_date(day()).len(), 1);
}

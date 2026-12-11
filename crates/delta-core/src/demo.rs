//! Seeds a brand new vault so the first launch is not an empty shell.

use crate::calendar::{Event, EventColor, EventStore};
use crate::model::{Journal, MorningItem, Priority, Todo};
use crate::notes::{create_note, write_note};
use crate::vault::Vault;
use anyhow::Result;
use chrono::{Duration, Local, NaiveTime};

const WELCOME: &str = "# Welcome to Delta\n\nA vault is just a folder. This one has two places:\n\n- `notes/` — every `.md` note, exactly like Obsidian. Edit these in any editor.\n- `journal/` — one file per day, and only for days you actually wrote in.\n\nThe calendar reads the todos straight out of the journal, so there is nothing to sync.\n\n## Try this\n\n1. Open **Journal** and tick a morning statement.\n2. Add a todo with a time and a priority.\n3. Open **Calendar** — that todo is already on today's cell.\n\nA blank day never creates a file. Clear everything and the day stops existing again.\n";

const DAILY_LOOP: &str = "# The daily loop\n\n## Morning\nOpen the journal, tick the statements you actually did, and set three priorities.\n\n## Todos\nEvery todo carries an optional time and a priority. The calendar only mirrors them, so\nthere is one source of truth.\n\n## Journal\nWrite freely at the end of the day. Nothing is judged, nothing is summarised.\n\nBack to [[Welcome to Delta]].\n";

const ROADMAP: &str = "# Delta roadmap\n\n- [x] Markdown notes with live preview\n- [x] Three-segment journal\n- [x] Calendar with reserved event blocks\n- [ ] Backlinks between notes\n- [ ] ICS export\n";

/// Create demo notes, one journal day and two events.
///
/// Only called when a vault was just created, so it never touches real data.
pub fn seed(vault: &Vault) -> Result<()> {
    create_note(vault, "Welcome to Delta", WELCOME)?;
    write_note(vault, "Guides/Daily loop.md", DAILY_LOOP)?;
    create_note(vault, "Roadmap", ROADMAP)?;

    let yesterday = Local::now().date_naive() - Duration::days(1);
    let mut day = Journal::new(yesterday);
    day.morning.push(MorningItem::new(
        "Set the day's three priorities",
        true,
    ));
    day.morning
        .push(MorningItem::new("Walk before opening the laptop", true));
    day.todos.push(
        Todo::new("Sketch the journal layout")
            .with_time(NaiveTime::from_hms_opt(9, 30, 0).unwrap())
            .with_priority(Priority::P1),
    );
    day.todos.push(
        Todo::new("Read a chapter")
            .with_priority(Priority::P3),
    );
    day.todos[1].set_done(true);
    day.body = "Started the day with a walk. The vault finally feels like a place, not a\nform to fill in.\n\nTomorrow: keep the todo list short enough to finish.".to_string();
    vault.save_journal(&day)?;

    let today = Local::now().date_naive();
    let mut store = EventStore::default();
    let mut standup = Event::new(
        "Team standup",
        today,
        NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
        Some(NaiveTime::from_hms_opt(9, 30, 0).unwrap()),
    );
    standup.color = EventColor::Blue;
    standup.notes = "Fifteen minutes, standing.".into();
    store.add(standup);

    let mut deep_work = Event::new(
        "Deep work: reserved",
        today,
        NaiveTime::from_hms_opt(14, 0, 0).unwrap(),
        Some(NaiveTime::from_hms_opt(16, 0, 0).unwrap()),
    );
    deep_work.color = EventColor::Amber;
    deep_work.notes = "Phone in the drawer, chat closed.".into();
    store.add(deep_work);

    vault.save_events(&store)?;
    Ok(())
}

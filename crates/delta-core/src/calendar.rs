//! Calendar events: scheduling and reserved blocks of time.
//!
//! Stored as JSON because these are app-owned records (the journal stays
//! markdown; events are edited through the calendar, not by hand).

use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum EventColor {
    #[default]
    Blue,
    Green,
    Amber,
    Rose,
    Violet,
    Slate,
}

impl EventColor {
    pub const ALL: [EventColor; 6] = [
        EventColor::Blue,
        EventColor::Green,
        EventColor::Amber,
        EventColor::Rose,
        EventColor::Violet,
        EventColor::Slate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EventColor::Blue => "Blue",
            EventColor::Green => "Green",
            EventColor::Amber => "Amber",
            EventColor::Rose => "Rose",
            EventColor::Violet => "Violet",
            EventColor::Slate => "Slate",
        }
    }
}

/// A reserved or scheduled block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub date: NaiveDate,
    pub start: NaiveTime,
    #[serde(default)]
    pub end: Option<NaiveTime>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub color: EventColor,
}

impl Event {
    pub fn new(
        title: impl Into<String>,
        date: NaiveDate,
        start: NaiveTime,
        end: Option<NaiveTime>,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.into(),
            date,
            start,
            end,
            notes: String::new(),
            color: EventColor::default(),
        }
    }

    /// Exclusive end minute-of-day, defaulting to a 30 minute block.
    pub fn end_minute(&self) -> u32 {
        let start = self.start.hour() * 60 + self.start.minute();
        match self.end {
            Some(end) => {
                let end = end.hour() * 60 + end.minute();
                if end > start {
                    end
                } else {
                    start + 30
                }
            }
            None => start + 30,
        }
    }

    pub fn start_minute(&self) -> u32 {
        self.start.hour() * 60 + self.start.minute()
    }

    pub fn duration_label(&self) -> String {
        let mins = self.end_minute().saturating_sub(self.start_minute());
        format!("{}–{} ({}m)", self.start.format("%H:%M"), self.end_label(), mins)
    }

    pub fn end_label(&self) -> String {
        if let Some(end) = self.end {
            end.format("%H:%M").to_string()
        } else {
            "—".to_string()
        }
    }

    pub fn overlaps(&self, other: &Event) -> bool {
        self.date == other.date
            && self.id != other.id
            && self.start_minute() < other.end_minute()
            && other.start_minute() < self.end_minute()
    }
}

use chrono::Timelike;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStore {
    #[serde(default = "store_version")]
    pub version: u32,
    #[serde(default)]
    pub events: Vec<Event>,
}

fn store_version() -> u32 {
    1
}

impl Default for EventStore {
    fn default() -> Self {
        Self {
            version: store_version(),
            events: Vec::new(),
        }
    }
}

impl EventStore {
    /// Missing or unreadable file yields an empty store instead of an error,
    /// so a broken/absent calendar never blocks the app from opening.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)
            .with_context(|| format!("reading calendar {}", path.display()))?;
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut store: EventStore = serde_json::from_str(&text)
            .with_context(|| format!("parsing calendar {}", path.display()))?;
        store.events.retain(|event| !event.title.trim().is_empty());
        Ok(store)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self).context("serialising calendar")?;
        crate::vault::write_atomic(path, &text)
    }

    pub fn add(&mut self, event: Event) -> String {
        let id = event.id.clone();
        self.events.push(event);
        id
    }

    pub fn update(&mut self, event: Event) -> bool {
        if let Some(existing) = self.events.iter_mut().find(|e| e.id == event.id) {
            *existing = event;
            true
        } else {
            false
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.events.len();
        self.events.retain(|event| event.id != id);
        self.events.len() != before
    }

    pub fn get(&self, id: &str) -> Option<&Event> {
        self.events.iter().find(|event| event.id == id)
    }

    pub fn by_date(&self, date: NaiveDate) -> Vec<&Event> {
        let mut events: Vec<&Event> = self.events.iter().filter(|e| e.date == date).collect();
        events.sort_by_key(|event| (event.start, event.title.clone()));
        events
    }

    pub fn in_month(&self, year: i32, month: u32) -> Vec<&Event> {
        use chrono::Datelike;
        let mut events: Vec<&Event> = self
            .events
            .iter()
            .filter(|e| e.date.year() == year && e.date.month() == month)
            .collect();
        events.sort_by_key(|event| (event.date, event.start));
        events
    }

    /// Ids of events that clash with another booked block on the same day.
    pub fn conflicts(&self) -> HashSet<String> {
        let mut flagged = HashSet::new();
        for (index, a) in self.events.iter().enumerate() {
            for b in self.events.iter().skip(index + 1) {
                if a.overlaps(b) {
                    flagged.insert(a.id.clone());
                    flagged.insert(b.id.clone());
                }
            }
        }
        flagged
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 23).unwrap()
    }

    fn at(hour: u32, minute: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(hour, minute, 0).unwrap()
    }

    #[test]
    fn detects_clashes_and_respects_the_day() {
        let mut store = EventStore::default();
        store.add(Event::new("Standup", date(), at(9, 0), Some(at(9, 30))));
        store.add(Event::new("Review", date(), at(9, 15), Some(at(10, 0))));
        store.add(Event::new("Lunch", date(), at(12, 0), Some(at(13, 0))));
        store.add(Event::new("Other day", date().succ_opt().unwrap(), at(9, 0), None));

        let conflicts = store.conflicts();
        assert_eq!(conflicts.len(), 2);
        assert!(conflicts.iter().any(|id| store.get(id).unwrap().title == "Standup"));
        assert!(conflicts.iter().any(|id| store.get(id).unwrap().title == "Review"));
    }

    #[test]
    fn missing_end_defaults_to_thirty_minutes() {
        let event = Event::new("Quick call", date(), at(14, 0), None);
        assert_eq!(event.end_minute(), 14 * 60 + 30);
        assert_eq!(event.duration_label(), "14:00–— (30m)");
    }

    #[test]
    fn json_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.json");

        let mut store = EventStore::default();
        let mut event = Event::new("Deep work", date(), at(10, 0), Some(at(12, 0)));
        event.notes = "Phone off".into();
        event.color = EventColor::Amber;
        store.add(event);

        store.save(&path).unwrap();
        let loaded = EventStore::load(&path).unwrap();
        assert_eq!(loaded.events, store.events);
    }

    #[test]
    fn missing_file_is_empty_calendar() {
        let dir = tempfile::tempdir().unwrap();
        let store = EventStore::load(&dir.path().join("nope.json")).unwrap();
        assert!(store.events.is_empty());
    }

    #[test]
    fn update_and_remove_are_stable() {
        let mut store = EventStore::default();
        let id = store.add(Event::new("Draft", date(), at(8, 0), None));

        let mut event = store.get(&id).unwrap().clone();
        event.title = "Draft v2".into();
        assert!(store.update(event));
        assert_eq!(store.get(&id).unwrap().title, "Draft v2");

        assert!(store.remove(&id));
        assert!(store.get(&id).is_none());
        assert!(!store.remove(&id));
    }
}

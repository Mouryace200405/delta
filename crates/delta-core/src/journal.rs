//! Parsing and serialising the daily journal markdown file.
//!
//! The format keeps the vault readable by hand and by Obsidian:
//!
//! ```md
//! ---
//! date: 2026-11-23
//! ---
//!
//! ## Morning
//! - [x] Lay out the day's three priorities
//!
//! ## Todos
//! - [ ] 08:30 p1 Draft the Q4 report
//!   due: 2026-11-24
//!   status: doing
//!   note: Talk to finance first.
//! - [ ] p3 Pick up parcel
//!
//! ## Journal
//! Whatever happened today.
//! ```
//!
//! The indented `key: value` lines under a todo are the card's extra fields, so
//! a kanban card keeps its due date, column and note in plain markdown.

use crate::model::{
    format_time, parse_time, Journal, MorningItem, Priority, Status, Todo, BODY_HEADING,
    MORNING_HEADING, TODOS_HEADING,
};
use chrono::NaiveDate;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Morning,
    Todos,
    Body,
}

/// Parse a journal file. Anything unexpected is ignored rather than fatal.
pub fn parse(date: NaiveDate, input: &str) -> Journal {
    let mut journal = Journal::new(date);
    let normalised = input.replace("\r\n", "\n");
    let mut lines = normalised.lines().peekable();

    skip_front_matter(&mut lines);

    let mut section = Section::None;
    let mut body: Vec<&str> = Vec::new();

    for line in lines {
        if let Some(next) = section_for_heading(line) {
            section = next;
            continue;
        }

        match section {
            Section::Morning => {
                if let Some((done, text)) = parse_task_line(line) {
                    if !text.is_empty() {
                        journal.morning.push(MorningItem::new(text, done));
                    }
                }
            }
            Section::Todos => {
                if let Some((done, text)) = parse_task_line(line) {
                    if !text.is_empty() {
                        journal.todos.push(parse_todo_body(&text, done));
                    }
                } else if let Some((key, value)) = parse_todo_meta(line) {
                    if let Some(todo) = journal.todos.last_mut() {
                        apply_todo_meta(todo, key, value);
                    }
                }
            }
            Section::Body => body.push(line),
            Section::None => {}
        }
    }

    journal.body = body.join("\n").trim_end().to_string();
    journal
}

/// Serialise a journal back to markdown.
pub fn to_markdown(journal: &Journal) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("date: {}\n", journal.date.format("%Y-%m-%d")));
    out.push_str("---\n\n");

    out.push_str(MORNING_HEADING);
    out.push('\n');
    for item in &journal.morning {
        if item.text.trim().is_empty() {
            continue;
        }
        out.push_str(if item.done { "- [x] " } else { "- [ ] " });
        out.push_str(item.text.trim());
        out.push('\n');
    }

    out.push('\n');
    out.push_str(TODOS_HEADING);
    out.push('\n');
    for todo in &journal.todos {
        if todo.text.trim().is_empty() {
            continue;
        }
        out.push_str(&todo_line(todo));
        out.push('\n');
        for line in todo_meta_lines(todo) {
            out.push_str(&line);
            out.push('\n');
        }
    }

    out.push('\n');
    out.push_str(BODY_HEADING);
    out.push('\n');
    let body = journal.body.trim_end();
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    }

    out
}

fn todo_line(todo: &Todo) -> String {
    let mut line = String::from(if todo.done { "- [x] " } else { "- [ ] " });
    if let Some(time) = todo.time {
        line.push_str(&format_time(time));
        line.push(' ');
    }
    line.push_str(todo.priority.code());
    line.push(' ');
    line.push_str(todo.text.trim());
    line
}

/// The card's extra fields, as indented lines under the todo.
///
/// A finished card needs no `status`: the checkbox already says `done`.
fn todo_meta_lines(todo: &Todo) -> Vec<String> {
    let mut lines = Vec::new();
    if !todo.done && todo.status != Status::Todo {
        lines.push(format!("  status: {}", todo.status.code()));
    }
    if let Some(due) = todo.due {
        lines.push(format!("  due: {}", due.format("%Y-%m-%d")));
    }
    let note = todo.note.trim_end();
    if !note.is_empty() {
        for line in note.lines() {
            if line.trim().is_empty() {
                lines.push("  note:".to_string());
            } else {
                lines.push(format!("  note: {line}"));
            }
        }
    }
    lines
}

/// Read one `key: value` line that belongs to the todo above it.
fn parse_todo_meta(line: &str) -> Option<(&str, &str)> {
    if !line.starts_with(' ') {
        return None;
    }
    let rest = line.trim_start();
    let (key, value) = rest.split_once(':')?;
    let key = key.trim();
    if !matches!(key, "status" | "due" | "note") {
        return None;
    }
    Some((key, value.strip_prefix(' ').unwrap_or(value)))
}

fn apply_todo_meta(todo: &mut Todo, key: &str, value: &str) {
    match key {
        "status" => {
            if let Some(status) = Status::parse(value) {
                todo.set_status(status);
            }
        }
        "due" => todo.due = NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").ok(),
        "note" => {
            if !todo.note.is_empty() {
                todo.note.push('\n');
            }
            todo.note.push_str(value);
        }
        _ => {}
    }
}

fn skip_front_matter<'a, I>(lines: &mut std::iter::Peekable<I>)
where
    I: Iterator<Item = &'a str>,
{
    // Only treat the very first line as front matter when it is exactly `---`.
    while matches!(lines.peek(), Some(line) if line.trim().is_empty()) {
        lines.next();
    }
    if matches!(lines.peek(), Some(line) if line.trim() == "---") {
        lines.next();
        while let Some(line) = lines.next() {
            if line.trim() == "---" {
                break;
            }
        }
    }
}

fn section_for_heading(line: &str) -> Option<Section> {
    let trimmed = line.trim();
    if trimmed.eq_ignore_ascii_case(MORNING_HEADING) {
        Some(Section::Morning)
    } else if trimmed.eq_ignore_ascii_case(TODOS_HEADING) {
        Some(Section::Todos)
    } else if trimmed.eq_ignore_ascii_case(BODY_HEADING) {
        Some(Section::Body)
    } else {
        None
    }
}

/// Parse `- [ ] text` / `* [x] text` into `(done, text)`.
pub fn parse_task_line(line: &str) -> Option<(bool, String)> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))?;

    let bytes = rest.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'[' || bytes[2] != b']' {
        return None;
    }
    let done = match bytes[1] {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    let mut text = &rest[3..];
    text = text.strip_prefix(' ').unwrap_or(text);
    Some((done, text.trim().to_string()))
}

/// Split leading `HH:MM` and `pN` markers off a todo body.
fn parse_todo_body(body: &str, done: bool) -> Todo {
    let mut rest = body.trim();
    let mut time = None;
    let mut priority = Priority::default();
    let mut priority_read = false;

    loop {
        let Some((head, tail)) = split_first_token(rest) else {
            break;
        };
        if time.is_none() {
            if let Some(parsed) = parse_time(head) {
                time = Some(parsed);
                rest = tail.trim_start();
                continue;
            }
        }
        if !priority_read {
            if let Some(parsed) = Priority::parse(head) {
                priority = parsed;
                priority_read = true;
                rest = tail.trim_start();
                continue;
            }
        }
        break;
    }

    Todo {
        text: rest.trim().to_string(),
        time,
        priority,
        done,
        status: if done { Status::Done } else { Status::Todo },
        due: None,
        note: String::new(),
    }
}

fn split_first_token(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    match text.find(char::is_whitespace) {
        Some(index) => Some((&text[..index], &text[index..])),
        None => Some((text, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 23).unwrap()
    }

    const SAMPLE: &str = "---\ndate: 2026-11-23\n---\n\n## Morning\n- [x] Lay out the day's three priorities\n- [ ] Water, no phone for 30 min\n\n## Todos\n- [ ] 08:30 p1 Draft the Q4 report\n- [x] p3 Pick up parcel\n- [ ] Call the dentist\n\n## Journal\nStarted with a walk.\n\nTwo paragraphs later.\n";

    #[test]
    fn parses_all_three_segments() {
        let journal = parse(date(), SAMPLE);

        assert_eq!(journal.date, date());
        assert_eq!(journal.morning.len(), 2);
        assert!(journal.morning[0].done);
        assert_eq!(journal.morning[1].text, "Water, no phone for 30 min");

        assert_eq!(journal.todos.len(), 3);
        assert_eq!(journal.todos[0].time, Some(NaiveTime::from_hms_opt(8, 30, 0).unwrap()));
        assert_eq!(journal.todos[0].priority, Priority::P1);
        assert_eq!(journal.todos[0].text, "Draft the Q4 report");
        assert!(journal.todos[1].done);
        assert_eq!(journal.todos[1].priority, Priority::P3);
        assert_eq!(journal.todos[1].time, None);
        assert_eq!(journal.todos[2].text, "Call the dentist");
        assert_eq!(journal.todos[2].priority, Priority::P2);

        assert!(journal.body.starts_with("Started with a walk."));
        assert!(journal.body.contains("Two paragraphs later."));
        // Body must not swallow the todo list.
        assert!(!journal.body.contains("Draft the Q4 report"));
    }

    #[test]
    fn round_trips_through_markdown() {
        let original = parse(date(), SAMPLE);
        let written = to_markdown(&original);
        let reparsed = parse(date(), &written);
        assert_eq!(original, reparsed);
        // Stable on a second pass too.
        assert_eq!(written, to_markdown(&reparsed));
    }

    #[test]
    fn handles_crlf_and_odd_spacing() {
        let text = SAMPLE.replace('\n', "\r\n");
        let journal = parse(date(), &text);
        assert_eq!(journal.todos.len(), 3);
        assert!(journal.body.contains("Started with a walk."));
    }

    #[test]
    fn empty_sections_parse_to_empty_day() {
        let journal = parse(date(), "---\ndate: 2026-11-23\n---\n\n## Morning\n\n## Todos\n\n## Journal\n\n");
        assert!(journal.morning.is_empty());
        assert!(journal.todos.is_empty());
        assert!(journal.body.is_empty());
    }

    #[test]
    fn body_can_contain_markdown_headings() {
        let text = "## Journal\n# A big heading\n## A subsection\nText\n";
        let journal = parse(date(), text);
        assert!(journal.body.contains("# A big heading"));
        assert!(journal.body.contains("## A subsection"));
    }

    #[test]
    fn task_line_variants() {
        assert_eq!(parse_task_line("- [ ] hi"), Some((false, "hi".to_string())));
        assert_eq!(parse_task_line("  * [x] done"), Some((true, "done".to_string())));
        assert_eq!(parse_task_line("+ [X] shout"), Some((true, "shout".to_string())));
        assert_eq!(parse_task_line("- [o] nope"), None);
        assert_eq!(parse_task_line("plain"), None);
    }

    #[test]
    fn todo_metadata_is_optional_and_order_tolerant() {
        let todo = parse_todo_body("p1 07:15 Early standup", false);
        assert_eq!(todo.priority, Priority::P1);
        assert_eq!(todo.time, Some(NaiveTime::from_hms_opt(7, 15, 0).unwrap()));
        assert_eq!(todo.text, "Early standup");

        let todo = parse_todo_body("Read a chapter", false);
        assert_eq!(todo.priority, Priority::P2);
        assert_eq!(todo.time, None);
        assert_eq!(todo.text, "Read a chapter");

        // A word that merely starts with p2 is plain text, not a priority marker.
        let todo = parse_todo_body("p2p notes for Friday", false);
        assert_eq!(todo.priority, Priority::P2);
        assert_eq!(todo.text, "p2p notes for Friday");
    }

    #[test]
    fn writes_times_and_priorities() {
        let mut journal = Journal::new(date());
        journal.todos.push(
            Todo::new("Standup")
                .with_time(NaiveTime::from_hms_opt(9, 0, 0).unwrap())
                .with_priority(Priority::P1),
        );
        let markdown = to_markdown(&journal);
        assert!(markdown.contains("- [ ] 09:00 p1 Standup"));

        let reparsed = parse(date(), &markdown);
        assert_eq!(reparsed.todos, journal.todos);
    }

    #[test]
    fn front_matter_is_optional() {
        let journal = parse(date(), "## Todos\n- [ ] no front matter\n");
        assert_eq!(journal.todos.len(), 1);
        assert_eq!(journal.todos[0].text, "no front matter");
    }

    #[test]
    fn card_fields_survive_markdown() {
        let mut journal = Journal::new(date());
        let mut todo = Todo::new("Draft the Q4 report").with_priority(Priority::P1);
        todo.set_status(Status::Doing);
        todo.due = NaiveDate::from_ymd_opt(2026, 11, 24);
        todo.note = "Talk to finance first.\nThen send the deck.".into();
        journal.todos.push(todo);

        let markdown = to_markdown(&journal);
        assert!(markdown.contains("  status: doing"), "{markdown}");
        assert!(markdown.contains("  due: 2026-11-24"), "{markdown}");
        assert!(
            markdown.contains("  note: Talk to finance first."),
            "{markdown}"
        );

        let reparsed = parse(date(), &markdown);
        assert_eq!(reparsed.todos[0].status, Status::Doing);
        assert_eq!(reparsed.todos[0].due, NaiveDate::from_ymd_opt(2026, 11, 24));
        assert_eq!(
            reparsed.todos[0].note,
            "Talk to finance first.\nThen send the deck."
        );
        assert!(!reparsed.todos[0].done);
        assert_eq!(reparsed, journal, "the whole day round-trips");

        // Finishing a card is the checkbox alone: the status line goes away.
        let mut finished = reparsed.clone();
        finished.todos[0].set_status(Status::Done);
        let markdown = to_markdown(&finished);
        assert!(
            markdown.contains("- [x] p1 Draft the Q4 report"),
            "{markdown}"
        );
        assert!(!markdown.contains("status: done"), "{markdown}");
        assert_eq!(parse(date(), &markdown).todos[0].status, Status::Done);
    }
}

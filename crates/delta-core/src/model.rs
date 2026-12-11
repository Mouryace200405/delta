use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

/// Heading used for the first journal segment (intentions for the day).
pub const MORNING_HEADING: &str = "## Morning";
/// Heading used for the second segment (the day's todos, mirrored by the calendar).
pub const TODOS_HEADING: &str = "## Todos";
/// Heading used for the third segment (free writing).
pub const BODY_HEADING: &str = "## Journal";

/// Todo priority. `P1` is the most important.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    P1,
    P2,
    P3,
}

impl Default for Priority {
    fn default() -> Self {
        Priority::P2
    }
}

impl Priority {
    pub const ALL: [Priority; 3] = [Priority::P1, Priority::P2, Priority::P3];

    pub fn code(self) -> &'static str {
        match self {
            Priority::P1 => "p1",
            Priority::P2 => "p2",
            Priority::P3 => "p3",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Priority::P1 => "High",
            Priority::P2 => "Medium",
            Priority::P3 => "Low",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "p1" | "high" => Some(Priority::P1),
            "p2" | "medium" | "med" => Some(Priority::P2),
            "p3" | "low" => Some(Priority::P3),
            _ => None,
        }
    }

    /// Cycle to the next priority, used by the "click to change" button.
    pub fn next(self) -> Self {
        match self {
            Priority::P1 => Priority::P2,
            Priority::P2 => Priority::P3,
            Priority::P3 => Priority::P1,
        }
    }
}

/// Where a card sits on the board: the three standard kanban columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Todo,
    Doing,
    Review,
    Done,
}

impl Default for Status {
    fn default() -> Self {
        Status::Todo
    }
}

impl Status {
    pub const ALL: [Status; 4] = [Status::Todo, Status::Doing, Status::Review, Status::Done];

    pub fn code(self) -> &'static str {
        match self {
            Status::Todo => "todo",
            Status::Doing => "doing",
            Status::Review => "review",
            Status::Done => "done",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Todo => "To do",
            Status::Doing => "In progress",
            Status::Review => "Review",
            Status::Done => "Done",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "todo" | "to do" | "backlog" => Some(Status::Todo),
            "doing" | "in progress" | "progress" => Some(Status::Doing),
            "review" | "in review" | "qa" | "check" => Some(Status::Review),
            "done" | "finished" => Some(Status::Done),
            _ => None,
        }
    }
}

/// One line of the morning segment: a step or statement for the start of the day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MorningItem {
    pub text: String,
    pub done: bool,
}

impl MorningItem {
    pub fn new(text: impl Into<String>, done: bool) -> Self {
        Self {
            text: text.into(),
            done,
        }
    }
}

/// One todo of the second segment. Time and date are carried here so the
/// calendar can read the journal directly (that is the "sync": one store).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub time: Option<NaiveTime>,
    pub priority: Priority,
    pub done: bool,
    /// The kanban column this card sits in.
    pub status: Status,
    /// Optional day the card is due, e.g. a follow-up that lands tomorrow.
    pub due: Option<NaiveDate>,
    /// Free-form card body; several lines are kept in the journal file.
    pub note: String,
}

impl Todo {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            time: None,
            priority: Priority::default(),
            done: false,
            status: Status::Todo,
            due: None,
            note: String::new(),
        }
    }

    pub fn with_time(mut self, time: NaiveTime) -> Self {
        self.time = Some(time);
        self
    }

    pub fn with_priority(mut self, priority: Priority) -> Self {
        self.priority = priority;
        self
    }

    pub fn with_status(mut self, status: Status) -> Self {
        self.set_status(status);
        self
    }

    pub fn with_due(mut self, due: NaiveDate) -> Self {
        self.due = Some(due);
        self
    }

    /// Move the card to a column, keeping the checkbox in step with `Done`.
    pub fn set_status(&mut self, status: Status) {
        self.status = status;
        self.done = status == Status::Done;
    }

    /// Tick or reopen the card, keeping its column in step.
    pub fn set_done(&mut self, done: bool) {
        self.done = done;
        self.status = if done {
            Status::Done
        } else if self.status == Status::Done {
            Status::Todo
        } else {
            self.status
        };
    }

    /// Compact label used by calendar chips: `09:30 · text`.
    pub fn chip_label(&self) -> String {
        match self.time {
            Some(time) => format!("{}  {}", format_time(time), self.text),
            None => self.text.clone(),
        }
    }
}

/// A whole day: three segments, all optional.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Journal {
    pub date: NaiveDate,
    pub morning: Vec<MorningItem>,
    pub todos: Vec<Todo>,
    pub body: String,
}

impl Journal {
    pub fn new(date: NaiveDate) -> Self {
        Self {
            date,
            morning: Vec::new(),
            todos: Vec::new(),
            body: String::new(),
        }
    }

    /// True when this day should not exist on disk.
    ///
    /// Any morning step the user added counts, checked or not: the template is a
    /// suggestion list, and only an explicit click copies a line into the day.
    pub fn is_empty(&self) -> bool {
        let morning_empty = !self.morning.iter().any(|item| !item.text.trim().is_empty());

        let todos_empty = !self
            .todos
            .iter()
            .any(|todo| !todo.text.trim().is_empty());

        morning_empty && todos_empty && self.body.trim().is_empty()
    }

    pub fn is_template_line(morning_template: &[String], text: &str) -> bool {
        is_template_line(morning_template, text)
    }

    /// True when the given template statement has been materialised in this day.
    pub fn has_morning(&self, text: &str) -> bool {
        let needle = text.trim();
        self.morning
            .iter()
            .any(|item| item.text.trim().eq_ignore_ascii_case(needle))
    }

    /// Indices of the todos sorted by time (untimed last), then priority.
    pub fn todo_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.todos.len()).collect();
        order.sort_by_key(|&i| {
            let todo = &self.todos[i];
            (todo.time.is_none(), todo.time, todo.priority, i)
        });
        order
    }

    pub fn open_todo_count(&self) -> usize {
        self.todos
            .iter()
            .filter(|todo| !todo.done && !todo.text.trim().is_empty())
            .count()
    }

    pub fn has_any_todo(&self) -> bool {
        self.todos.iter().any(|todo| !todo.text.trim().is_empty())
    }

    /// Drop blank rows so the serialised file stays clean.
    pub fn prune_blank_todos(&mut self) {
        self.todos.retain(|todo| !todo.text.trim().is_empty());
    }
}

pub fn is_template_line(morning_template: &[String], text: &str) -> bool {
    let needle = text.trim();
    !needle.is_empty()
        && morning_template
            .iter()
            .any(|line| line.trim().eq_ignore_ascii_case(needle))
}

pub fn format_time(time: NaiveTime) -> String {
    time.format("%H:%M").to_string()
}

pub fn parse_time(text: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(text.trim(), "%H:%M").ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 23).unwrap()
    }

    #[test]
    fn fresh_day_is_empty() {
        let journal = Journal::new(date());
        assert!(journal.is_empty());
    }

    #[test]
    fn morning_steps_count_as_content_even_when_unchecked() {
        let mut journal = Journal::new(date());
        journal.morning.push(MorningItem::new(
            "Set the day's three priorities",
            false,
        ));
        assert!(!journal.is_empty());
    }

    #[test]
    fn blank_morning_rows_do_not_count_as_content() {
        let mut journal = Journal::new(date());
        journal.morning.push(MorningItem::new("   ", false));
        assert!(journal.is_empty());
    }

    #[test]
    fn blank_todos_do_not_count_as_content() {
        let mut journal = Journal::new(date());
        journal.todos.push(Todo::new("   "));
        assert!(journal.is_empty());

        journal.todos[0].text = "Write the report".into();
        assert!(!journal.is_empty());
    }

    #[test]
    fn body_text_counts_as_content() {
        let mut journal = Journal::new(date());
        journal.body = "\n\n  \n".into();
        assert!(journal.is_empty());

        journal.body = "A real thought.".into();
        assert!(!journal.is_empty());
    }

    #[test]
    fn todo_order_sorts_time_then_priority() {
        let mut journal = Journal::new(date());
        journal.todos.push(Todo::new("no time")); // 0
        journal
            .todos
            .push(Todo::new("late").with_time(NaiveTime::from_hms_opt(17, 0, 0).unwrap())); // 1
        journal
            .todos
            .push(Todo::new("early").with_time(NaiveTime::from_hms_opt(8, 0, 0).unwrap())); // 2

        assert_eq!(journal.todo_order(), vec![2, 1, 0]);
    }

    #[test]
    fn priority_cycles_and_parses() {
        assert_eq!(Priority::P1.next(), Priority::P2);
        assert_eq!(Priority::P3.next(), Priority::P1);
        assert_eq!(Priority::parse("p1"), Some(Priority::P1));
        assert_eq!(Priority::parse("LOW"), Some(Priority::P3));
        assert_eq!(Priority::parse("urgent"), None);
    }

    #[test]
    fn the_column_and_the_checkbox_stay_in_step() {
        let mut todo = Todo::new("write");
        assert_eq!(todo.status, Status::Todo);
        assert!(!todo.done);

        todo.set_status(Status::Doing);
        assert!(!todo.done, "a card in progress is not finished");

        todo.set_status(Status::Done);
        assert!(todo.done);

        todo.set_done(false);
        assert_eq!(todo.status, Status::Todo, "reopening leaves Done");

        todo.set_status(Status::Doing);
        todo.set_done(true);
        assert_eq!(todo.status, Status::Done, "ticking moves the card to Done");
    }
}

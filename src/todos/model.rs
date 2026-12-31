// What a todo is: `Todo` and its parts (where, its rule), a draft as
// submitted and its checks, and the refusals forms show.

use serde::Deserialize;
use time::Date;

use crate::dates;
use crate::todos::repeat::Repeat;

// Longest accepted title, in characters.
pub(super) const MAX_TITLE: usize = 200;

// How deep sub-tasks go, in levels, the top one counted: validation, not
// the schema (`parent_id` and `todo_rows` go on), so raise it freely.
pub const MAX_DEPTH: i32 = 5;

pub struct Todo {
    pub id: i64,
    pub title: String,
    pub done: bool,
    pub due: Option<Date>,
    // Where: a place's id and name, or a kind of place's (any supermarket),
    // or neither (never both).
    pub place_id: Option<i64>,
    pub place: Option<String>,
    pub kind_id: Option<i64>,
    pub kind: Option<String>,
    // A sub-task's parent: its id and title.
    pub parent_id: Option<i64>,
    pub parent: Option<String>,
    // When it's due counting its parent's (a sub-task without a date of its
    // own has its parent's): what the calendar goes by.
    pub effective_due: Option<Date>,
    // Where, likewise: its own place if it has a place or kind, else its
    // parent's (what the places page goes by); and the parent's place's or
    // kind's name (what "Same as" means on a sub-task's edit page).
    pub effective_place_id: Option<i64>,
    pub parent_place: Option<String>,
    pub parent_kind: Option<String>,
    // Repeating: the rule's columns (`Todo::repeat`) and the series its
    // copies share.
    pub repeat_every: Option<i64>,
    pub repeat_unit: Option<String>,
    pub repeat_from: Option<String>,
    pub series_id: Option<i64>,
    // Its own tags, space-separated (`Todo::tags`). (A sub-task has its
    // todo's too, which the tag queries count.)
    pub tags: Option<String>,
    // Its stage before done, "todo" or "doing" (the board's columns), kept
    // while it's done, to go back to; and the day it was ticked.
    pub stage: String,
    pub done_on: Option<Date>,
    // What it's for: its own event, the title of its effective one (its
    // own, else its todo's, for a sub-task), and its todo's event's title.
    pub event_id: Option<i64>,
    pub event: Option<String>,
    pub parent_event: Option<String>,
    // How deep it is: 0 at the top, a sub-task 1, its sub-task 2.
    pub depth: i32,
}

// Where a todo is: a place, a kind of place (any place of it), or neither.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Where {
    Nowhere,
    Place(i64),
    Kind(i64),
}

impl Todo {
    // Whether it can have sub-tasks of its own (`MAX_DEPTH`).
    pub const fn takes_subtasks(&self) -> bool {
        self.depth < MAX_DEPTH - 1
    }

    // In progress: open, at the board's "doing" stage.
    pub fn in_progress(&self) -> bool {
        !self.done && self.stage == "doing"
    }

    // Its own tags, by name.
    pub fn tags(&self) -> Vec<&str> {
        let mut tags: Vec<&str> = self
            .tags
            .as_deref()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        tags.sort_by_key(|tag| tag.to_lowercase());
        tags
    }

    // Its rule, if it repeats.
    pub fn repeat(&self) -> Option<Repeat> {
        Repeat::from_columns(
            self.repeat_every,
            self.repeat_unit.as_deref(),
            self.repeat_from.as_deref(),
        )
    }

    // The kind of place it's at, its own or (having no place or kind of its
    // own) its parent's.
    pub fn effective_kind(&self) -> Option<&str> {
        match (self.place_id, &self.kind) {
            (None, None) => self.parent_kind.as_deref(),
            (_, kind) => kind.as_deref(),
        }
    }

    // Where it says it is ("at Tesco", "at any supermarket"), its own.
    pub fn at(&self) -> Option<String> {
        self.place
            .as_ref()
            .map(|place| format!("at {place}"))
            .or_else(|| self.kind.as_ref().map(|kind| format!("at any {kind}")))
    }

    // Its own event, id and title, if it has one.
    pub fn own_event(&self) -> Option<(i64, &str)> {
        self.event_id.zip(self.event.as_deref())
    }

    // Its title, and a sub-task's parent's, for views that show it away
    // from its parent: "Milk (Pick up groceries)".
    pub fn label(&self) -> String {
        self.parent.as_ref().map_or_else(
            || self.title.clone(),
            |parent| format!("{} ({parent})", self.title),
        )
    }
}

// The add form as submitted. A missing field defaults to empty, so it fails
// validation with a message rather than axum's bare rejection; an empty due
// date is none.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub title: String,
    pub due: String,
    // The edit page's place, a place's id or empty for none (the add form
    // doesn't send it).
    pub place: String,
    // The edit page's repeat rule: from (`due`, `done`, or empty for
    // none), every, unit.
    pub repeat_from: String,
    pub repeat_every: String,
    pub repeat_unit: String,
    // The edit page's tags, "ski-trip budget".
    pub tags: String,
    // The edit page's event, an event's id or empty for none.
    pub event: String,
}

// A refused add or edit: which field, and why.
#[derive(Clone, Copy)]
pub struct Refusal {
    pub field: &'static str,
    pub message: &'static str,
}

// A draft's title and due date, checked: what an add or an edit saves.
pub fn check(draft: &Draft) -> Result<(String, Option<Date>), Refusal> {
    let title = validate(&draft.title).map_err(|message| Refusal {
        field: "title",
        message,
    })?;
    let due = draft.due.trim();
    if due.is_empty() {
        return Ok((title, None));
    }
    dates::parse(due)
        .map(|due| (title, Some(due)))
        .ok_or(Refusal {
            field: "due",
            message: "Pick a date that exists.",
        })
}

#[derive(Clone, Copy)]
pub enum Direction {
    Up,
    Down,
}

// What's wrong with a line of text (a title, a place's name or address).
#[derive(Debug, PartialEq, Eq)]
pub enum TextProblem {
    Empty,
    Control,
    TooLong,
}

// A line of text with its whitespace tidied (runs of spaces, tabs or
// newlines, say from a paste, become one space), or what's wrong with it.
pub fn clean(text: &str) -> Result<String, TextProblem> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        Err(TextProblem::Empty)
    } else if text.chars().any(char::is_control) {
        // An escape or the like: harmless on the web (maud escapes) and in
        // the terminal (ratatui drops them), but never what was meant.
        Err(TextProblem::Control)
    } else if text.chars().count() > MAX_TITLE {
        Err(TextProblem::TooLong)
    } else {
        Ok(text)
    }
}

// A todo's title, cleaned, or what's wrong with it.
pub fn validate(title: &str) -> Result<String, &'static str> {
    clean(title).map_err(|problem| match problem {
        TextProblem::Empty => "Add a title.",
        TextProblem::Control => "Leave out special characters.",
        TextProblem::TooLong => "Keep it to 200 characters.",
    })
}

// How a todo's sub-tasks show: closed, open, open with the cursor in its
// add field (after adding one, or deleting one), or open with a refused
// add's draft and message.
#[derive(Clone, Copy)]
pub enum Open<'a> {
    No,
    Yes,
    Focused,
    Refused {
        title: &'a str,
        message: &'static str,
    },
}

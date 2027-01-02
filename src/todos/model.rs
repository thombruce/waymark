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
    // Where, its own: the places it can be done at and the kinds of place
    // (any pharmacy), ids and names, as many as it has (none: its
    // parent's, or nowhere).
    pub place_ids: Vec<i64>,
    pub places: Vec<String>,
    pub kind_ids: Vec<i64>,
    pub kinds: Vec<String>,
    // A sub-task's parent: its id and title.
    pub parent_id: Option<i64>,
    pub parent: Option<String>,
    // When it's due counting its parent's (a sub-task without a date of its
    // own has its parent's): what the calendar goes by.
    pub effective_due: Option<Date>,
    // Where, likewise: its own set if it has one, else its parent's (what
    // the places page and checklists go by: its places' ids, its kinds'
    // names); and the parent's set, by name (what "Same as" means on a
    // sub-task's edit page).
    pub effective_place_ids: Vec<i64>,
    pub effective_kinds: Vec<String>,
    pub parent_places: Vec<String>,
    pub parent_kinds: Vec<String>,
    // Repeating: the rule's columns (`Todo::repeat`) and the series its
    // copies share.
    pub repeat_every: Option<i64>,
    pub repeat_unit: Option<String>,
    pub repeat_from: Option<String>,
    pub repeat_on: Option<String>,
    pub series_id: Option<i64>,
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
    // Neither history (a repeating todo's done copy with a newer one) nor
    // under it: false only for the recently done shown beside the current
    // (`with_done_since`), drawn without actions.
    pub current: bool,
    // What it costs or brings in: minor units of the account's currency
    // (`money`), signed, in positive; none when it has no amount.
    pub amount: Option<i64>,
    pub currency: String,
    // Not before this day: its own, and its own else its nearest
    // ancestor's.
    pub starts: Option<Date>,
    pub effective_starts: Option<Date>,
}

// Where a todo is: places and kinds of place (any place of each), as many
// as it has; none of either is nowhere (a sub-task: its parent's).
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Where {
    pub places: Vec<i64>,
    pub kinds: Vec<i64>,
}

// A "where" said: "Boots, Tesco or any pharmacy"; None for nowhere.
pub fn where_label(places: &[String], kinds: &[String]) -> Option<String> {
    let mut items: Vec<String> = places.to_vec();
    items.extend(kinds.iter().map(|kind| format!("any {kind}")));
    let last = items.pop()?;
    Some(if items.is_empty() {
        last
    } else {
        format!("{} or {last}", items.join(", "))
    })
}

impl Todo {
    // Whether it can have sub-tasks of its own (`MAX_DEPTH`).
    pub const fn takes_subtasks(&self) -> bool {
        self.depth < MAX_DEPTH - 1
    }

    // Not yet started: its own start (else its nearest ancestor's) is after
    // `today`. An open todo's, as a done one is done whenever.
    pub fn not_yet(&self, today: Date) -> bool {
        !self.done && self.effective_starts.is_some_and(|starts| starts > today)
    }

    // Its own start, while it's still to come: what its row says.
    pub fn starts_later(&self, today: Date) -> Option<Date> {
        self.starts.filter(|starts| !self.done && *starts > today)
    }

    // In progress: open, at the board's "doing" stage.
    pub fn in_progress(&self) -> bool {
        !self.done && self.stage == "doing"
    }

    // Its rule, if it repeats.
    pub fn repeat(&self) -> Option<Repeat> {
        Repeat::from_columns(
            self.repeat_every,
            self.repeat_unit.as_deref(),
            self.repeat_from.as_deref(),
            self.repeat_on.as_deref(),
        )
    }

    // Where it says it is ("at Tesco", "at Boots or any pharmacy"), its
    // own.
    pub fn at(&self) -> Option<String> {
        where_label(&self.places, &self.kinds).map(|label| format!("at {label}"))
    }

    // Its amount said ("£12.00", "+£20.00"), if it has one.
    pub fn money(&self) -> Option<String> {
        self.amount
            .map(|amount| crate::money::format(amount, &self.currency))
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
    // The edit page's "where": the places and kinds ticked (the add form
    // sends none). Read from the form's pairs, as `places` and `kinds`
    // repeat (as on a place's edit page).
    #[serde(skip)]
    pub places: Vec<i64>,
    #[serde(skip)]
    pub kinds: Vec<i64>,
    // The edit page's repeat rule: from (`due`, `done`, or empty for
    // none), every, unit.
    pub repeat_from: String,
    pub repeat_every: String,
    pub repeat_unit: String,
    // "last" for the month's last day (the edit page's checkbox).
    pub repeat_on: String,
    // The edit page's event, an event's id or empty for none.
    pub event: String,
    // The edit page's amount, positive ("12.50", empty for none), and
    // which way it goes (`cost`, the default, or `income`).
    pub amount: String,
    pub direction: String,
    // The edit page's start, a date or empty for any time.
    pub starts: String,
}

impl Draft {
    // The edit page's form, from its pairs. A place or kind that isn't a
    // number is dropped, as on a place's edit page (no form sends one).
    pub fn from_pairs(pairs: Vec<(String, String)>) -> Self {
        let mut draft = Self::default();
        for (key, value) in pairs {
            match key.as_str() {
                "title" => draft.title = value,
                "due" => draft.due = value,
                "repeat_from" => draft.repeat_from = value,
                "repeat_on" => draft.repeat_on = value,
                "starts" => draft.starts = value,
                "repeat_every" => draft.repeat_every = value,
                "repeat_unit" => draft.repeat_unit = value,
                "event" => draft.event = value,
                "amount" => draft.amount = value,
                "direction" => draft.direction = value,
                "places" => draft.places.extend(value.trim().parse::<i64>().ok()),
                "kinds" => draft.kinds.extend(value.trim().parse::<i64>().ok()),
                _ => {}
            }
        }
        draft
    }
}

// A refused add or edit: which field, and why (Sherwood's).
pub use sherwood::form::Refusal;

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

// An open todo at a located place, once for each it can be done at
// (`at_located_places`: the map's stops).
pub struct TodoAtPlace {
    pub todo_id: i64,
    // A sub-task's labelled with its todo: "Milk (Pick up groceries)".
    pub title: String,
    pub due: Option<Date>,
    // Its effective start: it shows on no day before it.
    pub starts: Option<Date>,
    pub place_id: i64,
    pub place: String,
    pub lat: f64,
    pub lon: f64,
    // The kinds of place it's here as ("supermarket"), when it's here by
    // kind and not by the place itself.
    pub via: Vec<String>,
}

// An open repeating todo, as the calendar projects it: its title, its
// open copy's date, its rule and the series' first date (its day of the
// month), and its amount. Only top-level todos repeat.
pub struct Repeating {
    pub id: i64,
    pub title: String,
    pub due: Date,
    pub repeat_every: Option<i64>,
    pub repeat_unit: Option<String>,
    pub repeat_from: Option<String>,
    pub repeat_on: Option<String>,
    pub first: Option<Date>,
    pub amount: Option<i64>,
    pub currency: String,
}

impl Repeating {
    // The days its copies will come on, from `since` through `until`.
    pub fn upcoming(&self, today: Date, window: (Date, Date)) -> Vec<Date> {
        Repeat::from_columns(
            self.repeat_every,
            self.repeat_unit.as_deref(),
            self.repeat_from.as_deref(),
            self.repeat_on.as_deref(),
        )
        .map_or_else(Vec::new, |rule| {
            rule.upcoming(self.due, self.first, today, window)
        })
    }

    pub fn money(&self) -> Option<String> {
        self.amount
            .map(|amount| crate::money::format(amount, &self.currency))
    }
}

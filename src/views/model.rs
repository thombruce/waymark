// A saved view: its settings, the summary of them, and its form.
use serde::Deserialize;

use crate::todos::{self, Refusal};

// When a view's todos are due.
pub(super) const DUES: [(&str, &str); 4] = [
    ("any", "any time"),
    ("soon", "due today or overdue"),
    ("week", "due within a week"),
    ("undated", "without a date"),
];

// How its done todos show.
pub(super) const DONES: [(&str, &str); 2] =
    [("sink", "done ones last"), ("hide", "done ones hidden")];

#[derive(sqlx::FromRow)]
pub(super) struct View {
    pub(super) id: i64,
    pub(super) name: String,
    pub(super) due: String,
    pub(super) done: String,
}

// "+ski-trip or +gear · due within a week · done ones hidden".
pub(super) fn summary(view: &View, tags: &[String]) -> String {
    let tags = if tags.is_empty() {
        "everything".to_owned()
    } else {
        tags.iter()
            .map(|tag| format!("+{tag}"))
            .collect::<Vec<_>>()
            .join(" or ")
    };
    let label = |options: &[(&str, &'static str)], value: &str| {
        options
            .iter()
            .find(|(key, _)| *key == value)
            .map_or("", |(_, label)| *label)
    };
    format!(
        "{tags} · {} · {}",
        label(&DUES, &view.due),
        label(&DONES, &view.done)
    )
}

// The form as submitted.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub(super) name: String,
    pub(super) tags: String,
    pub(super) due: String,
    pub(super) done: String,
}

// What a draft saves: its name, tags' ids, and settings.
pub(super) struct Checked {
    pub(super) name: String,
    pub(super) tags: Vec<i64>,
    pub(super) due: &'static str,
    pub(super) done: &'static str,
}

pub(super) fn is_duplicate(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(sqlx::error::DatabaseError::is_unique_violation)
}

pub(super) const DUPLICATE: Refusal = Refusal {
    field: "name",
    message: "You already have a view with that name.",
};

// Where the cursor goes after `ticked` is ticked: nowhere new if it's still
// listed (its checkbox keeps it); else the next listed after it, else the
// one before.
pub(super) fn next_focus(before: &[i64], after: &[todos::Todo], ticked: i64) -> Option<i64> {
    let listed = |id: &i64| after.iter().any(|todo| todo.id == *id);
    if listed(&ticked) {
        return None;
    }
    let at = before.iter().position(|id| *id == ticked)?;
    let (earlier, later) = before.split_at(at);
    later
        .iter()
        .find(|id| listed(id))
        .or_else(|| earlier.iter().rev().find(|id| listed(id)))
        .copied()
}

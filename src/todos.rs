// The todo list at /todos: add, mark done, delete, move up or down. Every
// action is a plain form that posts and redirects back (post/redirect/get);
// with htmx, it answers with only what changed: the item, or the list.
// Sub-tasks (one level) sit under their parent in a <details>, "2 of 5
// done"; acting on one answers with its parent's item, open.
use std::collections::{HashMap, HashSet};

use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{Htmx, SiteContent, page};
use sqlx::{SqliteConnection, SqlitePool};
use time::Date;

use crate::dates;
use crate::repeat::Repeat;

// Longest accepted title, in characters.
const MAX_TITLE: usize = 200;

#[derive(sqlx::FromRow)]
pub struct Todo {
    pub id: i64,
    pub title: String,
    pub done: bool,
    // When it's due: an ISO date, or None.
    pub due: Option<String>,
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
    pub effective_due: Option<String>,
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
}

// Where a todo is: a place, a kind of place (any place of it), or neither.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Where {
    Nowhere,
    Place(i64),
    Kind(i64),
}

impl Todo {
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

    // Its title, and a sub-task's parent's, for views that show it away
    // from its parent: "Milk (Pick up groceries)".
    pub fn label(&self) -> String {
        self.parent.as_ref().map_or_else(
            || self.title.clone(),
            |parent| format!("{} ({parent})", self.title),
        )
    }
}

// The query reading `Todo`s, with their place's name and their parent; the
// rest of the statement (WHERE, ORDER BY) appended.
macro_rules! select_todos {
    ($($rest:tt)*) => {
        concat!(
            "SELECT t.id, t.title, t.done, t.due, t.place_id, p.name AS place,
                    t.parent_id, pt.title AS parent, COALESCE(t.due, pt.due) AS effective_due,
                    t.kind_id, k.name AS kind,
                    CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.place_id
                        ELSE t.place_id END AS effective_place_id,
                    pp.name AS parent_place, pk.name AS parent_kind,
                    t.repeat_every, t.repeat_unit, t.repeat_from, t.series_id,
                    (SELECT group_concat(g.name, ' ') FROM todo_tags tt JOIN tags g ON g.id = tt.tag_id
                     WHERE tt.todo_id = t.id) AS tags
             FROM todos t LEFT JOIN places p ON p.id = t.place_id
                 LEFT JOIN kinds k ON k.id = t.kind_id
                 LEFT JOIN todos pt ON pt.id = t.parent_id
                 LEFT JOIN places pp ON pp.id = pt.place_id
                 LEFT JOIN kinds pk ON pk.id = pt.kind_id ",
            $($rest)*
        )
    };
}

// Whether the todo aliased `$t` is a repeating todo's history: a done copy
// with a newer copy in its series (copies' ids grow). The one definition,
// for every query that leaves history out.
macro_rules! is_history {
    ($t:literal) => {
        concat!(
            "(",
            $t,
            ".done AND ",
            $t,
            ".series_id IS NOT NULL AND EXISTS (SELECT 1 FROM todos n
              WHERE n.series_id = ",
            $t,
            ".series_id AND n.id > ",
            $t,
            ".id))"
        )
    };
}
pub(crate) use is_history;

// What's current: not history, nor a sub-task of history. (For
// `select_todos!`, whose todo is `t` and parent `pt`.)
macro_rules! current {
    () => {
        concat!(
            "NOT ",
            is_history!("t"),
            " AND NOT (pt.id IS NOT NULL AND ",
            is_history!("pt"),
            ")"
        )
    };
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

// Which todo's sub-tasks to show open (`?open=17`): where a plain post
// about a sub-task returns to.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Opened {
    // Text, so a bad value is ignored rather than refused.
    open: String,
}

// GET /todos[?open=17]
pub async fn show(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Query(opened): Query<Opened>,
) -> Response {
    let open = opened.open.trim().parse().ok().map(|id| (id, Open::Yes));
    let draft = Draft::default();
    list_page(&pool, &content, StatusCode::OK, &draft, None, false, open).await
}

// POST /todos — add to the end of the list.
pub async fn add(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    // `+tag` words are its tags; the rest is the title.
    let checked = crate::tags::title_and_tags(&draft.title)
        .map_err(|message| Refusal {
            field: "title",
            message,
        })
        .and_then(|(title, tags)| {
            let stripped = Draft {
                title,
                due: draft.due.clone(),
                ..Draft::default()
            };
            let (title, due) = check(&stripped)?;
            Ok((title, due, tags))
        });
    let (title, due, tags) = match checked {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return if hx.fragment() {
                list_fragment(&pool, &content, status, &draft, Some(refusal), true).await
            } else {
                list_page(&pool, &content, status, &draft, Some(refusal), true, None).await
            };
        }
    };
    if let Err(err) = insert_tagged(&pool, &title, due, &tags).await {
        return unavailable(&hx, &content, "adding a todo", &err);
    }
    if hx.fragment() {
        list_fragment(
            &pool,
            &content,
            StatusCode::OK,
            &Draft::default(),
            None,
            true,
        )
        .await
    } else {
        Redirect::to("/todos").into_response()
    }
}

// The done checkbox as submitted: present (`done=on`) when ticked.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Done {
    done: Option<String>,
}

// POST /todos/{id}/done — ticked or not, as the checkbox says. Set, not
// toggled, so a repeated post can't flip it back.
pub async fn done(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(form): Form<Done>,
) -> Response {
    match set_done(&pool, id, form.done.is_some()).await {
        Err(err) => unavailable(&hx, &content, "marking a todo", &err),
        // A sub-task answers with its parent, open, so "2 of 5" stays true;
        // a repeating todo ticked, or one that's gone (deleted elsewhere),
        // with the list (its next copy in its place).
        Ok(todo) if hx.fragment() => {
            match todo.map(|t| (t.parent_id, t.done && t.repeat().is_some())) {
                Some((Some(parent), _)) => item_fragment(&pool, &content, parent, Open::Yes).await,
                Some((None, false)) => item_fragment(&pool, &content, id, Open::No).await,
                Some((None, true)) => {
                    let next = next_copy(&pool, id).await.ok().flatten();
                    let focus = next.map_or(Focus::None, Focus::Todo);
                    let draft = Draft::default();
                    list_fragment(&pool, &content, StatusCode::OK, &draft, None, focus).await
                }
                None => {
                    let draft = Draft::default();
                    list_fragment(&pool, &content, StatusCode::OK, &draft, None, false).await
                }
            }
        }
        Ok(todo) => back_to(todo.and_then(|t| t.parent_id)),
    }
}

// POST /todos/{id}/delete
pub async fn delete(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let parent = match find(&pool, id).await {
        Ok(todo) => todo.and_then(|t| t.parent_id),
        Err(err) => return unavailable(&hx, &content, "deleting a todo", &err),
    };
    if let Err(err) = remove(&pool, id).await {
        return unavailable(&hx, &content, "deleting a todo", &err);
    }
    match parent {
        _ if !hx.fragment() => back_to(parent),
        // A sub-task: its parent without it, focus in its add field (the
        // button pressed is gone).
        Some(parent) => item_fragment(&pool, &content, parent, Open::Focused).await,
        // The list without it, focus back in the form: the button pressed is
        // gone, and focus mustn't drop to the top of the page.
        None => {
            let draft = Draft::default();
            list_fragment(&pool, &content, StatusCode::OK, &draft, None, true).await
        }
    }
}

#[derive(Clone, Copy)]
pub enum Direction {
    Up,
    Down,
}

// The new order after a drag: todo ids, comma-separated, first to last.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Order {
    order: String,
    // Whose sub-tasks these are; empty for the list's todos.
    parent: String,
}

// POST /todos/order — the list's todos, or one todo's sub-tasks (`parent`),
// in a new order (dragging). Needs JS, so only htmx sends it, but a plain
// post redirects back like the others.
pub async fn order(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Form(order): Form<Order>,
) -> Response {
    let ids: Vec<i64> = order
        .order
        .split(',')
        .filter_map(|id| id.trim().parse().ok())
        .collect();
    let parent = order.parent.trim().parse::<i64>().ok();
    // Only a todo has sub-tasks to order: for anything else (a sub-task, one
    // that's gone), change nothing and answer with the list as it is.
    if let Some(parent) = parent {
        match find(&pool, parent).await {
            Ok(Some(todo)) if todo.parent_id.is_none() => {}
            Ok(_) if hx.fragment() => {
                let draft = Draft::default();
                return list_fragment(&pool, &content, StatusCode::OK, &draft, None, false).await;
            }
            Ok(_) => return Redirect::to("/todos").into_response(),
            Err(err) => return unavailable(&hx, &content, "reordering todos", &err),
        }
    }
    if let Err(err) = set_order(&pool, parent, &ids).await {
        return unavailable(&hx, &content, "reordering todos", &err);
    }
    // Sub-tasks: their parent answers, open.
    if let Some(parent) = parent {
        return if hx.fragment() {
            item_fragment(&pool, &content, parent, Open::Yes).await
        } else {
            back_to(Some(parent))
        };
    }
    if hx.fragment() {
        list_fragment(
            &pool,
            &content,
            StatusCode::OK,
            &Draft::default(),
            None,
            false,
        )
        .await
    } else {
        Redirect::to("/todos").into_response()
    }
}

// Renumber one set of siblings (the list's todos, or one todo's
// sub-tasks): the ids given first, in that order, then any the page didn't
// know of (added elsewhere since), in their current order. Unknown and
// repeated ids, and ids from another set, are ignored.
async fn set_order(pool: &SqlitePool, parent: Option<i64>, ids: &[i64]) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM todos WHERE parent_id IS ? ORDER BY position, id")
            .bind(parent)
            .fetch_all(&mut *tx)
            .await?;
    let known: HashSet<i64> = current.iter().copied().collect();
    let mut placed = HashSet::new();
    let given = ids
        .iter()
        .copied()
        .filter(|id| known.contains(id) && placed.insert(*id));
    let order: Vec<i64> = given.collect();
    let rest = current.into_iter().filter(|id| !placed.contains(id));
    for (position, id) in (1_i64..).zip(order.into_iter().chain(rest)) {
        sqlx::query("UPDATE todos SET position = ? WHERE id = ?")
            .bind(position)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

// POST /todos/{id}/up and /down — swap places with the neighbour.
pub async fn move_up(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    reorder(&pool, &hx, &content, id, Direction::Up).await
}

pub async fn move_down(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    reorder(&pool, &hx, &content, id, Direction::Down).await
}

async fn reorder(
    pool: &SqlitePool,
    hx: &Htmx,
    content: &SiteContent,
    id: i64,
    direction: Direction,
) -> Response {
    // At either end nothing moves, and the list is shown as it is.
    if let Err(err) = swap_with_neighbour(pool, id, direction).await {
        return unavailable(hx, content, "moving a todo", &err);
    }
    // A sub-task moves among its siblings: its parent answers, open.
    let parent = match find(pool, id).await {
        Ok(todo) => todo.and_then(|t| t.parent_id),
        Err(err) => return unavailable(hx, content, "moving a todo", &err),
    };
    if let Some(parent) = parent {
        return if hx.fragment() {
            item_fragment(pool, content, parent, Open::Yes).await
        } else {
            back_to(Some(parent))
        };
    }
    if hx.fragment() {
        list_fragment(
            pool,
            content,
            StatusCode::OK,
            &Draft::default(),
            None,
            false,
        )
        .await
    } else {
        Redirect::to("/todos").into_response()
    }
}

// The list's writes, shared by the web handlers and the terminal.

// Add to the end of the list, due when given.
#[cfg(test)]
pub async fn insert(pool: &SqlitePool, title: &str, due: Option<Date>) -> Result<i64, sqlx::Error> {
    insert_tagged(pool, title, due, &[]).await
}

// Add to the end of the list with these tags, together.
pub async fn insert_tagged(
    pool: &SqlitePool,
    title: &str,
    due: Option<Date>,
    tags: &[String],
) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO todos (title, due, position)
         VALUES (?, ?, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos)) RETURNING id",
    )
    .bind(title)
    .bind(due.map(|due| due.to_string()))
    .fetch_one(&mut *tx)
    .await?;
    crate::tags::add(&mut tx, id, tags).await?;
    tx.commit().await?;
    Ok(id)
}

// Add a sub-task to the end of a parent's; None if the parent is gone or is
// itself a sub-task (one level only).
#[cfg(test)]
pub async fn insert_subtask(
    pool: &SqlitePool,
    parent: i64,
    title: &str,
) -> Result<Option<i64>, sqlx::Error> {
    insert_subtask_tagged(pool, parent, title, &[]).await
}

// A sub-task with these tags, together; None if there's no such todo to
// add to.
pub async fn insert_subtask_tagged(
    pool: &SqlitePool,
    parent: i64,
    title: &str,
    tags: &[String],
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO todos (title, parent_id, position)
         SELECT ?, id, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos)
         FROM todos WHERE id = ? AND parent_id IS NULL RETURNING id",
    )
    .bind(title)
    .bind(parent)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = id {
        crate::tags::add(&mut tx, id, tags).await?;
    }
    tx.commit().await?;
    Ok(id)
}

// A todo's sub-tasks, in order.
pub async fn subtasks(pool: &SqlitePool, parent: i64) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE t.parent_id = ? ORDER BY t.position, t.id"
    ))
    .bind(parent)
    .fetch_all(pool)
    .await
}

// A write refused because a place it names doesn't exist (deleted since).
pub fn is_foreign_key_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(sqlx::error::DatabaseError::is_foreign_key_violation)
}

// One todo, if it exists.
pub async fn find(pool: &SqlitePool, id: i64) -> Result<Option<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!("WHERE t.id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await
}

// A todo's title and due date; false if it's gone.
pub async fn update(
    pool: &SqlitePool,
    id: i64,
    title: &str,
    due: Option<Date>,
    at: Where,
    repeat: Option<Repeat>,
    tags: &[String],
) -> Result<bool, sqlx::Error> {
    let (place, kind) = match at {
        Where::Nowhere => (None, None),
        Where::Place(place) => (Some(place), None),
        Where::Kind(kind) => (None, Some(kind)),
    };
    // The todo and its tags together.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let saved = sqlx::query(
        "UPDATE todos SET title = ?, due = ?, place_id = ?, kind_id = ?,
             repeat_every = ?, repeat_unit = ?, repeat_from = ? WHERE id = ?",
    )
    .bind(title)
    .bind(due.map(|due| due.to_string()))
    .bind(place)
    .bind(kind)
    .bind(repeat.map(|r| r.every))
    .bind(repeat.map(|r| r.unit.column()))
    .bind(repeat.map(|r| r.from.column()))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return Ok(false);
    }
    crate::tags::set(&mut tx, id, tags).await?;
    tx.commit().await?;
    Ok(true)
}

// Just its due date (the terminal's `w`), so it can't undo a title edited
// meanwhile; false if it's gone.
pub async fn set_due(pool: &SqlitePool, id: i64, due: Option<Date>) -> Result<bool, sqlx::Error> {
    sqlx::query("UPDATE todos SET due = ? WHERE id = ?")
        .bind(due.map(|due| due.to_string()))
        .bind(id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected() > 0)
}

// Ticked or not; None if it's gone.
// (Read back rather than RETURNING, which can't join the place's name.)
// Ticking a repeating one makes its next copy, in the same transaction.
pub async fn set_done(pool: &SqlitePool, id: i64, done: bool) -> Result<Option<Todo>, sqlx::Error> {
    let today = dates::today();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        // History stays done: unticking it would open a second copy.
        concat!(
            "UPDATE todos AS t SET done = ?1, done_on = CASE WHEN ?1 THEN COALESCE(done_on, ?2) END
             WHERE t.id = ?3 AND NOT ",
            is_history!("t")
        ),
    )
    .bind(done)
    .bind(today.to_string())
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if done {
        roll(&mut tx, id, today).await?;
    }
    tx.commit().await?;
    find(pool, id).await
}

// Done, or not done again; false if it's gone. (The terminal's `d`.)
pub async fn toggle_done(pool: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let today = dates::today();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // The right-hand sides read the row as it was.
    let now: Option<bool> = sqlx::query_scalar(
        // History stays done (nothing to toggle).
        concat!(
            "UPDATE todos AS t SET done = NOT done, done_on = CASE WHEN done THEN NULL ELSE ? END
             WHERE t.id = ? AND NOT ",
            is_history!("t"),
            " RETURNING done"
        ),
    )
    .bind(today.to_string())
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if now == Some(true) {
        roll(&mut tx, id, today).await?;
    }
    tx.commit().await?;
    Ok(now.is_some())
}

// A repeating todo just ticked: its next copy (same title, place or kind,
// rule and series, at the next date), with its sub-tasks again, unticked.
// Not for a sub-task, nor if the series already has an open copy (a second
// tick of the same one).
async fn roll(tx: &mut SqliteConnection, id: i64, today: Date) -> Result<(), sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Ticked {
        title: String,
        due: Option<String>,
        place_id: Option<i64>,
        kind_id: Option<i64>,
        parent_id: Option<i64>,
        position: i64,
        repeat_every: Option<i64>,
        repeat_unit: Option<String>,
        repeat_from: Option<String>,
        series_id: Option<i64>,
    }
    let ticked: Option<Ticked> = sqlx::query_as(
        "SELECT title, due, place_id, kind_id, parent_id, position,
                repeat_every, repeat_unit, repeat_from, series_id
         FROM todos WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(ticked) = ticked.filter(|t| t.parent_id.is_none()) else {
        return Ok(());
    };
    let rule = Repeat::from_columns(
        ticked.repeat_every,
        ticked.repeat_unit.as_deref(),
        ticked.repeat_from.as_deref(),
    );
    let Some(rule) = rule else {
        return Ok(());
    };
    let series = ticked.series_id.unwrap_or(id);
    let open: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM todos WHERE series_id = ? AND id != ? AND NOT done LIMIT 1",
    )
    .bind(series)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if open.is_some() {
        return Ok(());
    }
    // Months keep the series' day: its first copy's, else this one's.
    let first: Option<Option<String>> = sqlx::query_scalar("SELECT due FROM todos WHERE id = ?")
        .bind(series)
        .fetch_optional(&mut *tx)
        .await?;
    let due = ticked.due.as_deref().and_then(dates::parse);
    let first = first.flatten().as_deref().and_then(dates::parse);
    let day = crate::repeat::series_day(due, first, today);
    let Some(next) = rule.next(due, day, today) else {
        return Ok(());
    };
    sqlx::query("UPDATE todos SET series_id = ? WHERE id = ?")
        .bind(series)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let copy: i64 = sqlx::query_scalar(
        "INSERT INTO todos (title, due, place_id, kind_id, position,
                            repeat_every, repeat_unit, repeat_from, series_id)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&ticked.title)
    .bind(next.to_string())
    .bind(ticked.place_id)
    .bind(ticked.kind_id)
    .bind(ticked.position)
    .bind(rule.every)
    .bind(rule.unit.column())
    .bind(rule.from.column())
    .bind(series)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO todos (title, place_id, kind_id, parent_id, position)
         SELECT title, place_id, kind_id, ?, position FROM todos WHERE parent_id = ?",
    )
    .bind(copy)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    // Its tags too (its sub-tasks', ponytail: not yet).
    sqlx::query(
        "INSERT INTO todo_tags (todo_id, tag_id) SELECT ?, tag_id FROM todo_tags WHERE todo_id = ?",
    )
    .bind(copy)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

// A repeating todo's open copy (its next, once it's ticked).
async fn next_copy(pool: &SqlitePool, id: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT n.id FROM todos t JOIN todos n ON n.series_id = t.series_id
         WHERE t.id = ? AND NOT n.done ORDER BY n.id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

// A series' done copies, the latest first: when each was done (or due).
pub async fn history(pool: &SqlitePool, series: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COALESCE(done_on, due, '') FROM todos
         WHERE (series_id = ?1 OR id = ?1) AND done ORDER BY id DESC LIMIT 12",
    )
    .bind(series)
    .fetch_all(pool)
    .await
}

pub async fn remove(pool: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM todos WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map(|_| ())
}

// Swap positions with the todo just above or below (among its siblings), in
// one transaction, and say whether it moved: at either end (or for a todo
// that's gone) it doesn't. IMMEDIATE takes the write lock up front: a deferred transaction
// that reads, then writes, can fail with "busy" when another write overlaps.
pub async fn swap_with_neighbour(
    pool: &SqlitePool,
    id: i64,
    direction: Direction,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let found = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT position, parent_id FROM todos WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((position, parent)) = found else {
        return Ok(false);
    };
    // Among its siblings: the list's todos, or one parent's sub-tasks.
    let neighbour = match direction {
        Direction::Up => {
            concat!(
                "SELECT t.id, t.position FROM todos t WHERE t.position < ? AND t.parent_id IS ?
                 AND NOT ",
                is_history!("t"),
                " ORDER BY t.position DESC, t.id DESC LIMIT 1"
            )
        }
        Direction::Down => {
            concat!(
                "SELECT t.id, t.position FROM todos t WHERE t.position > ? AND t.parent_id IS ?
                 AND NOT ",
                is_history!("t"),
                " ORDER BY t.position ASC, t.id ASC LIMIT 1"
            )
        }
    };
    let Some((other, other_position)) = sqlx::query_as::<_, (i64, i64)>(neighbour)
        .bind(position)
        .bind(parent)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(false);
    };
    for (todo, to) in [(id, other_position), (other, position)] {
        sqlx::query("UPDATE todos SET position = ? WHERE id = ?")
            .bind(to)
            .bind(todo)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(true)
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

// The todos due from `first` to `last` (inclusive), in due order, sub-tasks
// by their own date or their parent's. Dates are stored zero-padded ISO, so
// text order is date order.
pub async fn due_between(
    pool: &SqlitePool,
    first: Date,
    last: Date,
) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        // History shows (when it was due), but not its sub-tasks.
        "WHERE COALESCE(t.due, pt.due) BETWEEN ? AND ? AND NOT (pt.id IS NOT NULL AND ",
        is_history!("pt"),
        ") ORDER BY effective_due, COALESCE(pt.position, t.position), t.parent_id IS NOT NULL,
             t.position, t.id"
    ))
    .bind(first.to_string())
    .bind(last.to_string())
    .fetch_all(pool)
    .await
}

// Titles to suggest as one's typed (`<datalist>`): every title kept (done
// or not; a deleted todo's goes with it), once each ignoring case, spelled
// as its most recently added todo spells it (an older one edited since
// doesn't count), the most recently added first.
// ponytail: the latest 100, by a scan and group-by on every list read and
// row action; an index on `title COLLATE NOCASE` if that ever shows.
// Ranking by how often (for staples), and picking one copying its place
// and sub-tasks (templates), later.
pub async fn suggestions(pool: &SqlitePool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT title FROM todos
         WHERE id IN (SELECT MAX(id) FROM todos GROUP BY title COLLATE NOCASE)
         ORDER BY id DESC LIMIT 100",
    )
    .fetch_all(pool)
    .await
}

// The suggestions, for the title fields that name it (`list="suggestions"`);
// `oob` in a row's answer, which htmx then swaps in for the page's by id.
pub fn suggestions_list(titles: &[String], oob: bool) -> Markup {
    html! {
        datalist id="suggestions" hx-swap-oob=[oob.then_some("true")] {
            @for title in titles { option value=(title) {} }
        }
    }
}

// Everything that can be done at a place, in list order: todos at it, at a
// kind it is, and sub-tasks taking either from their todo (done ones too;
// the place's page sinks them).
pub async fn at_place(pool: &SqlitePool, place: i64) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE (?1 = CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.place_id
                ELSE t.place_id END
            OR CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.kind_id
                ELSE t.kind_id END IN (SELECT kind_id FROM place_kinds WHERE place_id = ?1))
         AND ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .bind(place)
    .fetch_all(pool)
    .await
}

// A tag's todos, current, in list order: those with it, and sub-tasks of
// those (which have their todo's tags too).
pub async fn tagged(pool: &SqlitePool, tag: i64) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE (EXISTS (SELECT 1 FROM todo_tags WHERE todo_id = t.id AND tag_id = ?1)
            OR EXISTS (SELECT 1 FROM todo_tags WHERE todo_id = pt.id AND tag_id = ?1))
         AND ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .bind(tag)
    .fetch_all(pool)
    .await
}

// A saved view's todos, current, in list order: with any of its tags (or
// their todo's), or every todo if it has none; due as its filter says (by
// their own date or their todo's: today or before, by `week_end`, or
// undated); done ones too unless it hides them (and, by date, only those
// done today).
pub async fn in_view(
    pool: &SqlitePool,
    view: i64,
    due: &str,
    done: &str,
    today: Date,
    week_end: Date,
) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE (NOT EXISTS (SELECT 1 FROM view_tags WHERE view_id = ?1)
            OR EXISTS (SELECT 1 FROM todo_tags tt JOIN view_tags vt ON vt.tag_id = tt.tag_id
                       WHERE vt.view_id = ?1 AND tt.todo_id IN (t.id, pt.id)))
         AND CASE ?2
             WHEN 'soon' THEN COALESCE(t.due, pt.due) <= ?3
             WHEN 'week' THEN COALESCE(t.due, pt.due) <= ?4
             WHEN 'undated' THEN COALESCE(t.due, pt.due) IS NULL
             ELSE 1 END
         AND (?5 = 'sink' OR NOT t.done)
         -- By date, done ones only if done today: today's progress, not
         -- every dated todo ever ticked.
         AND (?2 NOT IN ('soon', 'week') OR NOT t.done OR t.done_on = ?3)
         AND ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .bind(view)
    .bind(due)
    .bind(today.to_string())
    .bind(week_end.to_string())
    .bind(done)
    .fetch_all(pool)
    .await
}

// Every todo, sub-tasks included, in list order: each todo, then its
// sub-tasks. (Positions rank siblings, so a sub-task sorts by its parent's
// first, then its own.)
pub async fn todos(pool: &SqlitePool) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .fetch_all(pool)
    .await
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

// One todo's item (with its sub-tasks), for htmx to swap; the list if it's
// gone.
async fn item_fragment(
    pool: &SqlitePool,
    content: &SiteContent,
    id: i64,
    open: Open<'_>,
) -> Response {
    let status = match open {
        Open::Refused { .. } => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::OK,
    };
    let read = async {
        let todo = find(pool, id).await?;
        Ok::<_, sqlx::Error>((todo, subtasks(pool, id).await?, suggestions(pool).await?))
    };
    match read.await {
        Ok((Some(todo), subs, titles)) => {
            let subs: Vec<&Todo> = subs.iter().collect();
            let markup = html! {
                (item(&todo, &subs, open, false, content, dates::today()))
                // Out of band: a sub-task just added is suggested next time.
                (suggestions_list(&titles, true))
            };
            (status, Html(markup.into_string())).into_response()
        }
        // Gone (deleted elsewhere): the list as it is.
        Ok((None, _, _)) => {
            let draft = Draft::default();
            list_fragment(pool, content, StatusCode::OK, &draft, None, false).await
        }
        Err(err) => {
            tracing::error!("reading a todo: {err}");
            fragment_error()
        }
    }
}

// Where a plain post returns: the list, with a sub-task's parent open.
fn back_to(parent: Option<i64>) -> Response {
    let to = parent.map_or_else(|| "/todos".to_owned(), |p| format!("/todos?open={p}"));
    Redirect::to(&to).into_response()
}

// The add-a-sub-task form as submitted; `back=edit` when it came from the
// parent's edit page, which a plain post returns to.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct SubDraft {
    title: String,
    back: String,
}

// POST /todos/{id}/subtasks — add one to the end of a todo's sub-tasks.
pub async fn add_subtask(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<SubDraft>,
) -> Response {
    let (title, tags) = match crate::tags::title_and_tags(&draft.title) {
        Ok(checked) => checked,
        Err(message) if hx.fragment() => {
            let open = Open::Refused {
                title: &draft.title,
                message,
            };
            return item_fragment(&pool, &content, id, open).await;
        }
        Err(message) if draft.back == "edit" => {
            return crate::edit::refused_subtask(&pool, &content, id, &draft.title, message).await;
        }
        Err(message) => {
            let open = Some((
                id,
                Open::Refused {
                    title: &draft.title,
                    message,
                },
            ));
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            let empty = Draft::default();
            return list_page(&pool, &content, status, &empty, None, false, open).await;
        }
    };
    match insert_subtask_tagged(&pool, id, &title, &tags).await {
        Err(err) => unavailable(&hx, &content, "adding a sub-task", &err),
        // Gone, or itself a sub-task: nothing to add to; the list as it is.
        Ok(None) if hx.fragment() => {
            let draft = Draft::default();
            list_fragment(&pool, &content, StatusCode::OK, &draft, None, false).await
        }
        Ok(None) => Redirect::to("/todos").into_response(),
        Ok(Some(_)) if hx.fragment() => item_fragment(&pool, &content, id, Open::Focused).await,
        // Back to the edit page, the cursor in the field for the next.
        Ok(Some(_)) if draft.back == "edit" => {
            Redirect::to(&format!("/todos/{id}/edit?adding=1")).into_response()
        }
        Ok(Some(_)) => back_to(Some(id)),
    }
}

async fn list_page(
    pool: &SqlitePool,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: impl Into<Focus>,
    open: Option<(i64, Open<'_>)>,
) -> Response {
    let focus = focus.into();
    match read_list(pool).await {
        Ok((todos, titles)) => {
            let body = html! {
                h1 { "Todos" }
                // Where a failed write's message goes, outside the list so
                // the list and a typed draft survive it.
                div id="todo-status" role="alert" {}
                (list(&todos, &titles, content, draft, problem, focus, open))
                script type="module" src=(content.asset_href("todos.js")) {}
            };
            (status, Html(page("Todos", &body, content))).into_response()
        }
        Err(err) => {
            tracing::error!("reading todos: {err}");
            let body = html! { h1 { "Todos" } p { (UNAVAILABLE) } };
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html(page("Todos", &body, content)),
            )
                .into_response()
        }
    }
}

// The list and the titles to suggest.
async fn read_list(pool: &SqlitePool) -> Result<(Vec<Todo>, Vec<String>), sqlx::Error> {
    Ok((todos(pool).await?, suggestions(pool).await?))
}

// The list section alone, for htmx to swap in place of the old one.
async fn list_fragment(
    pool: &SqlitePool,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: impl Into<Focus>,
) -> Response {
    let focus = focus.into();
    // Retargeted, as a request about a row (a sub-task that's gone, say)
    // can fall back to the whole list: it replaces the list, never the row.
    match read_list(pool).await {
        Ok((todos, titles)) => (
            status,
            [("hx-retarget", "#todos"), ("hx-reswap", "outerHTML")],
            Html(list(&todos, &titles, content, draft, problem, focus, None).into_string()),
        )
            .into_response(),
        Err(err) => {
            tracing::error!("reading todos: {err}");
            fragment_error()
        }
    }
}

pub const UNAVAILABLE: &str = "Waymark can't reach its database right now.";

// A failed write: the error page, or for htmx a fragment (`fragment_error`).
fn unavailable(hx: &Htmx, content: &SiteContent, doing: &str, err: &sqlx::Error) -> Response {
    tracing::error!("{doing}: {err}");
    if hx.fragment() {
        fragment_error()
    } else {
        let body = html! { h1 { "Todos" } p role="alert" { (UNAVAILABLE) } };
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Html(page("Todos", &body, content)),
        )
            .into_response()
    }
}

// The message for htmx: in `#todo-status`, outside the list, whatever the
// request was swapping, so the list, a row with its sub-tasks, and a typed
// draft all stay.
fn fragment_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [("hx-retarget", "#todo-status"), ("hx-reswap", "innerHTML")],
        Html(UNAVAILABLE),
    )
        .into_response()
}

// Where the cursor goes when the list is drawn: the add form (after an
// add, a delete, a refusal), a todo's checkbox (a repeating one's next,
// after ticking it), or nowhere (htmx keeps it on the control used).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    None,
    Form,
    Todo(i64),
}

impl From<bool> for Focus {
    fn from(form: bool) -> Self {
        if form { Self::Form } else { Self::None }
    }
}

// The add form and the list: what an add or a move swaps.
fn list(
    todos: &[Todo],
    titles: &[String],
    content: &SiteContent,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: Focus,
    open: Option<(i64, Open<'_>)>,
) -> Markup {
    let today = dates::today();
    let mut subs: HashMap<i64, Vec<&Todo>> = HashMap::new();
    for todo in todos {
        if let Some(parent) = todo.parent_id {
            subs.entry(parent).or_default().push(todo);
        }
    }
    let top: Vec<&Todo> = todos.iter().filter(|t| t.parent_id.is_none()).collect();
    let open_for = |id: i64| {
        open.filter(|(open, _)| *open == id)
            .map_or(Open::No, |(_, open)| open)
    };
    html! {
        section id="todos" {
            // In the section, so each swap of it brings the latest.
            (suggestions_list(titles, false))
            form method="post" action="/todos"
                hx-post="/todos" hx-target="#todos" hx-swap="outerHTML" {
                (fields("New todo", draft, problem, focus == Focus::Form))
                button { "Add" }
            }
            @if top.is_empty() {
                p { "Nothing to do." }
            } @else {
                // Draggable with JS (assets/todos.js, which loads SortableJS
                // from this URL); the ↑/↓ buttons work without.
                ul data-sortable=(content.asset_href("vendor/sortable.esm.js")) {
                    @for todo in top {
                        @let todo_subs = subs.get(&todo.id).map_or(&[][..], Vec::as_slice);
                        @let focused = focus == Focus::Todo(todo.id);
                        (item(todo, todo_subs, open_for(todo.id), focused, content, today))
                    }
                }
            }
        }
    }
}

// The title and due-date inputs, with a refusal's message, shared by the
// add form and the edit page. The field a refusal is about is marked
// invalid, described by it, and takes the focus; otherwise, when focusing,
// the title does.
pub fn fields(title_label: &str, draft: &Draft, problem: Option<Refusal>, focus: bool) -> Markup {
    let refused = |field: &str| problem.filter(|p| p.field == field).map(|p| p.field);
    let focused = |field: &str| focus && problem.map_or("title", |p| p.field) == field;
    html! {
        // The repeat fields' messages are shown in their fieldset.
        @if let Some(problem) = problem.filter(|p| !p.field.starts_with("repeat_")) {
            div id=(format!("{}-error", problem.field)) role="alert" {
                ul { li { (problem.message) } }
            }
        }
        label for="title" { (title_label) }
        input id="title" name="title" value=(draft.title) required list="suggestions"
            autofocus[focused("title")]
            maxlength=(MAX_TITLE) autocomplete="off"
            aria-invalid=[refused("title").map(|_| "true")]
            aria-describedby=[refused("title").map(|f| format!("{f}-error"))];
        label for="due" { "Due (optional)" }
        input id="due" name="due" type="date" value=(draft.due)
            autofocus[focused("due")]
            aria-invalid=[refused("due").map(|_| "true")]
            aria-describedby=[refused("due").map(|f| format!("{f}-error"))];
    }
}

// One todo, a checklist row: what ticking it swaps. The checkbox is first,
// in its own form (Drizzle's checklist shape), and htmx posts it on change;
// without JS a Save button does. The title is its label, so it names the
// checkbox and ticking it ticks the box. Each other action is a button in
// its own form, so it works without JS; htmx swaps the list (moves,
// delete). Controls have ids so htmx keeps focus on the one used.
//
// A todo with sub-tasks ends in a <details>: "2 of 5 done" at the end of the
// row, then, below it, the sub-tasks (rows like this, dragged within it)
// and a form to add one. A sub-task's actions answer with its parent's item, so they
// target that.
// `focused`: the cursor on its checkbox when drawn (a repeating todo's next,
// just made by ticking the last).
fn item(
    todo: &Todo,
    subs: &[&Todo],
    open: Open<'_>,
    focused: bool,
    content: &SiteContent,
    today: Date,
) -> Markup {
    let action = |verb: &str| format!("/todos/{}/{verb}", todo.id);
    let checkbox = format!("done-{}", todo.id);
    let is_sub = todo.parent_id.is_some();
    // A sub-task's actions answer with its parent; a todo's moves and delete
    // with the list.
    let parent_target = todo.parent_id.map(|parent| format!("#todo-{parent}"));
    let list_target = parent_target.clone().unwrap_or_else(|| "#todos".to_owned());
    let done_target = parent_target.unwrap_or_else(|| "closest li".to_owned());
    let delete_label = match subs.len() {
        0 => format!("Delete: {}", todo.title),
        1 => format!("Delete: {} and its sub-task", todo.title),
        n => format!("Delete: {} and its {n} sub-tasks", todo.title),
    };
    html! {
        li id=(format!("todo-{}", todo.id)) data-id=(todo.id) {
            // hx-sync: a second tick while the first is in flight replaces it
            // (safe, as done is set, not toggled), rather than queueing on
            // a form the first answer swaps out, which htmx then drops.
            form method="post" action=(action("done"))
                hx-post=(action("done")) hx-trigger="change" hx-sync="this:replace"
                hx-target=(done_target) hx-swap="outerHTML" {
                // autocomplete=off: Firefox restores checkbox states on reload
                // by position, which puts ticks on the wrong rows if the list
                // changed elsewhere.
                input type="checkbox" id=(checkbox) name="done" checked[todo.done]
                    autocomplete="off" autofocus[focused]
                    aria-describedby=[described_by(todo)];
                noscript { button aria-label=(format!("Save: {}", todo.title)) { "Save" } }
            }
            label for=(checkbox) { (todo.title) }
            @if let Some(at) = todo.at() {
                span id=(format!("place-{}", todo.id)) data-place { (at) }
            }
            @if let Some(due) = &todo.due {
                (due_date(todo.id, due, todo.done, today))
            }
            @if let Some(rule) = todo.repeat() {
                span id=(format!("repeat-{}", todo.id)) data-repeat { "↻ " (rule.label()) }
            }
            @let tags = todo.tags();
            @if !tags.is_empty() {
                span data-tags {
                    @for (n, tag) in tags.iter().enumerate() {
                        @if n > 0 { " " }
                        a href=(format!("/tags/{tag}")) { "+" (tag) }
                    }
                }
            }
            a href=(format!("/todos/{}/edit", todo.id))
                aria-label=(format!("Edit: {}", todo.title)) {
                (icon(content, "pencil"))
            }
            // "list" or "sub": each list drags only its own rows' handles
            // (the list's would otherwise catch a sub-task's, and drag its
            // parent).
            span data-handle=(if is_sub { "sub" } else { "list" }) hidden aria-hidden="true"
                title="Drag to reorder" {
                (icon(content, "grip-vertical"))
            }
            form method="post" action=(action("up"))
                hx-post=(action("up")) hx-target=(list_target) hx-swap="outerHTML" {
                button id=(format!("up-{}", todo.id))
                    aria-label=(format!("Move up: {}", todo.title)) {
                    (icon(content, "chevron-up"))
                }
            }
            form method="post" action=(action("down"))
                hx-post=(action("down")) hx-target=(list_target) hx-swap="outerHTML" {
                button id=(format!("down-{}", todo.id))
                    aria-label=(format!("Move down: {}", todo.title)) {
                    (icon(content, "chevron-down"))
                }
            }
            form method="post" action=(action("delete"))
                hx-post=(action("delete")) hx-target=(list_target) hx-swap="outerHTML" {
                button id=(format!("delete-{}", todo.id)) aria-label=(delete_label) {
                    (icon(content, "trash-2"))
                }
            }
            // Last, so keyboard and reading order are the row's own first,
            // then its sub-tasks: the summary ends the row, the contents
            // drop below it (waymark.css).
            @if !subs.is_empty() || !matches!(open, Open::No) {
                (subtask_list(todo, subs, open, content, today))
            }
        }
    }
}

// A todo's sub-tasks, under a "2 of 5 done" disclosure, with the form to
// add one (its first comes from the todo's edit page).
fn subtask_list(
    todo: &Todo,
    subs: &[&Todo],
    open: Open<'_>,
    content: &SiteContent,
    today: Date,
) -> Markup {
    let done = subs.iter().filter(|sub| sub.done).count();
    let input = format!("subtask-{}", todo.id);
    let error = format!("subtask-{}-error", todo.id);
    let (draft, problem) = match open {
        Open::Refused { title, message } => (title, Some(message)),
        _ => ("", None),
    };
    let action = format!("/todos/{}/subtasks", todo.id);
    html! {
        details id=(format!("subtasks-{}", todo.id)) open[!matches!(open, Open::No)] {
            @if subs.is_empty() {
                summary { "No sub-tasks" }
            } @else {
                summary aria-label=(format!("Sub-tasks: {done} of {} done", subs.len())) {
                    (done) " of " (subs.len()) " done"
                }
            }
            @if !subs.is_empty() {
                // Draggable within the todo only (assets/todos.js).
                ul data-sortable=(content.asset_href("vendor/sortable.esm.js")) data-parent=(todo.id) {
                    @for sub in subs { (item(sub, &[], Open::No, false, content, today)) }
                }
            }
            form method="post" action=(action)
                hx-post=(action) hx-target=(format!("#todo-{}", todo.id)) hx-swap="outerHTML" {
                @if let Some(problem) = problem {
                    div id=(error) role="alert" { (problem) }
                }
                label for=(input) { "Add to " (todo.title) }
                input id=(input) name="title" value=(draft) required list="suggestions"
                    maxlength=(MAX_TITLE)
                    autocomplete="off"
                    autofocus[matches!(open, Open::Focused | Open::Refused { .. })]
                    aria-invalid=[problem.map(|_| "true")]
                    aria-describedby=[problem.map(|_| error.as_str())];
                button { "Add" }
            }
        }
    }
}

// What describes a todo's checkbox beside its title: its place and date,
// when it has them, so a screen reader hears them with it.
fn described_by(todo: &Todo) -> Option<String> {
    let ids: Vec<String> = [
        todo.at().map(|_| format!("place-{}", todo.id)),
        todo.due.as_ref().map(|_| format!("due-{}", todo.id)),
        todo.repeat().map(|_| format!("repeat-{}", todo.id)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!ids.is_empty()).then(|| ids.join(" "))
}

// When a todo is due, short ("30 Dec"); one not done by then says so, in
// words rather than only colour (data-overdue styles it), beside the
// <time>, whose content is the date alone. The id lets the checkbox be
// described by it, so a screen reader hears the date with the title.
pub fn due_date(todo_id: i64, due: &str, done: bool, today: Date) -> Markup {
    let date = dates::parse(due);
    let overdue = !done && date.is_some_and(|date| date < today);
    let text = date.map_or_else(|| due.to_owned(), |date| dates::label(date, today));
    html! {
        span id=(format!("due-{todo_id}")) data-due data-overdue[overdue] {
            time datetime=(due) { (text) }
            @if overdue { ", overdue" }
        }
    }
}

// A Lucide icon from the sprite (assets/icons.svg), drawn in the text
// colour. Decoration: the button around it carries the name.
pub fn icon(content: &SiteContent, name: &str) -> Markup {
    let href = format!("{}#{name}", content.asset_href("icons.svg"));
    html! {
        // viewBox and a 1em size: drawn sensibly even without the stylesheet.
        svg aria-hidden="true" viewBox="0 0 24 24" width="1em" height="1em"
            fill="none" stroke="currentColor" stroke-width="2"
            stroke-linecap="round" stroke-linejoin="round" {
            use href=(href) {}
        }
    }
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::validate;

    #[tokio::test]
    async fn a_missing_place_is_a_foreign_key_violation() -> Result<(), Box<dyn std::error::Error>>
    {
        let pool = crate::connect("sqlite::memory:").await?;
        super::insert(&pool, "Milk", None).await?;
        let Err(err) =
            super::update(&pool, 1, "Milk", None, super::Where::Place(99), None, &[]).await
        else {
            return Err("a missing place was accepted".into());
        };
        assert!(super::is_foreign_key_violation(&err), "{err}");
        Ok(())
    }

    #[test]
    fn titles_are_trimmed_and_bounded() {
        assert_eq!(validate("  Milk  ").as_deref(), Ok("Milk"));
        assert!(validate("   ").is_err());
        assert!(validate(&"x".repeat(200)).is_ok());
        assert!(validate(&"x".repeat(201)).is_err());
        // Pasted tabs and newlines become spaces; other controls are refused.
        assert_eq!(
            validate("Milk\tand\n\n eggs").as_deref(),
            Ok("Milk and eggs")
        );
        assert!(validate("\u{1b}[31mMilk").is_err());
    }
}

// The todo list at /todos: add, mark done, delete, move up or down. Every
// action is a plain form that posts and redirects back (post/redirect/get);
// with htmx, it answers with only what changed: the item, or the list.
use std::collections::HashSet;

use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{Htmx, SiteContent, page};
use sqlx::SqlitePool;
use time::Date;

use crate::dates;

// Longest accepted title, in characters.
const MAX_TITLE: usize = 200;

#[derive(sqlx::FromRow)]
pub struct Todo {
    pub id: i64,
    pub title: String,
    pub done: bool,
    // When it's due: an ISO date, or None.
    pub due: Option<String>,
    // Where: a place's id and name, or None.
    pub place_id: Option<i64>,
    pub place: Option<String>,
}

// The query reading `Todo`s, with their place's name; the rest of the
// statement (WHERE, ORDER BY) appended.
macro_rules! select_todos {
    ($rest:literal) => {
        concat!(
            "SELECT t.id, t.title, t.done, t.due, t.place_id, p.name AS place
             FROM todos t LEFT JOIN places p ON p.id = t.place_id ",
            $rest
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

// GET /todos
pub async fn show(State(pool): State<SqlitePool>, content: SiteContent) -> Response {
    list_page(
        &pool,
        &content,
        StatusCode::OK,
        &Draft::default(),
        None,
        false,
    )
    .await
}

// POST /todos — add to the end of the list.
pub async fn add(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    let (title, due) = match check(&draft) {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return if hx.fragment() {
                list_fragment(&pool, &content, status, &draft, Some(refusal), true).await
            } else {
                list_page(&pool, &content, status, &draft, Some(refusal), true).await
            };
        }
    };
    if let Err(err) = insert(&pool, &title, due).await {
        return unavailable(&hx, &content, "adding a todo", &err, Scope::List);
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
        Err(err) => unavailable(&hx, &content, "marking a todo", &err, Scope::Item),
        // A todo that's gone (deleted elsewhere) leaves the list.
        Ok(todo) if hx.fragment() => Html(
            todo.map(|t| item(&t, &content, dates::today()))
                .unwrap_or_default()
                .into_string(),
        )
        .into_response(),
        Ok(_) => Redirect::to("/todos").into_response(),
    }
}

// POST /todos/{id}/delete
pub async fn delete(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match remove(&pool, id).await {
        Err(err) => unavailable(&hx, &content, "deleting a todo", &err, Scope::List),
        // The list without it, focus back in the form: the button pressed is
        // gone, and focus mustn't drop to the top of the page.
        Ok(()) if hx.fragment() => {
            list_fragment(
                &pool,
                &content,
                StatusCode::OK,
                &Draft::default(),
                None,
                true,
            )
            .await
        }
        Ok(()) => Redirect::to("/todos").into_response(),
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
}

// POST /todos/order — the whole list in a new order (dragging). Needs JS, so
// only htmx sends it, but a plain post redirects back like the others.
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
    if let Err(err) = set_order(&pool, &ids).await {
        return unavailable(&hx, &content, "reordering todos", &err, Scope::List);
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

// Renumber every todo: the ids given first, in that order, then any the
// page didn't know of (added elsewhere since), in their current order.
// Unknown and repeated ids are ignored.
async fn set_order(pool: &SqlitePool, ids: &[i64]) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: Vec<i64> = sqlx::query_scalar("SELECT id FROM todos ORDER BY position, id")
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
        return unavailable(hx, content, "moving a todo", &err, Scope::List);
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
pub async fn insert(pool: &SqlitePool, title: &str, due: Option<Date>) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO todos (title, due, position)
         VALUES (?, ?, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos))",
    )
    .bind(title)
    .bind(due.map(|due| due.to_string()))
    .execute(pool)
    .await
    .map(|_| ())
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
    place: Option<i64>,
) -> Result<bool, sqlx::Error> {
    sqlx::query("UPDATE todos SET title = ?, due = ?, place_id = ? WHERE id = ?")
        .bind(title)
        .bind(due.map(|due| due.to_string()))
        .bind(place)
        .bind(id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected() > 0)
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
pub async fn set_done(pool: &SqlitePool, id: i64, done: bool) -> Result<Option<Todo>, sqlx::Error> {
    sqlx::query("UPDATE todos SET done = ? WHERE id = ?")
        .bind(done)
        .bind(id)
        .execute(pool)
        .await?;
    find(pool, id).await
}

// Done, or not done again; false if it's gone. (The terminal's `d`.)
pub async fn toggle_done(pool: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    sqlx::query("UPDATE todos SET done = NOT done WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected() > 0)
}

pub async fn remove(pool: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM todos WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map(|_| ())
}

// Swap positions with the todo just above or below, in one transaction, and
// say whether it moved: at either end (or for a todo that's gone) it
// doesn't. IMMEDIATE takes the write lock up front: a deferred transaction
// that reads, then writes, can fail with "busy" when another write overlaps.
pub async fn swap_with_neighbour(
    pool: &SqlitePool,
    id: i64,
    direction: Direction,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let Some(position) = sqlx::query_scalar::<_, i64>("SELECT position FROM todos WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(false);
    };
    let neighbour = match direction {
        Direction::Up => {
            "SELECT id, position FROM todos WHERE position < ? ORDER BY position DESC LIMIT 1"
        }
        Direction::Down => {
            "SELECT id, position FROM todos WHERE position > ? ORDER BY position ASC LIMIT 1"
        }
    };
    let Some((other, other_position)) = sqlx::query_as::<_, (i64, i64)>(neighbour)
        .bind(position)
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

// The todos due from `first` to `last` (inclusive), in due order. Dates are
// stored zero-padded ISO, so text order is date order.
pub async fn due_between(
    pool: &SqlitePool,
    first: Date,
    last: Date,
) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE t.due BETWEEN ? AND ? ORDER BY t.due, t.position, t.id"
    ))
    .bind(first.to_string())
    .bind(last.to_string())
    .fetch_all(pool)
    .await
}

pub async fn todos(pool: &SqlitePool) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!("ORDER BY t.position, t.id"))
        .fetch_all(pool)
        .await
}

async fn list_page(
    pool: &SqlitePool,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: bool,
) -> Response {
    match todos(pool).await {
        Ok(todos) => {
            let body = html! {
                h1 { "Todos" }
                // Where a failed write's message goes, outside the list so
                // the list and a typed draft survive it.
                div id="todo-status" role="alert" {}
                (list(&todos, content, draft, problem, focus))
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

// The list section alone, for htmx to swap in place of the old one.
async fn list_fragment(
    pool: &SqlitePool,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: bool,
) -> Response {
    match todos(pool).await {
        Ok(todos) => (
            status,
            Html(list(&todos, content, draft, problem, focus).into_string()),
        )
            .into_response(),
        Err(err) => {
            tracing::error!("reading todos: {err}");
            fragment_error(Scope::List)
        }
    }
}

pub const UNAVAILABLE: &str = "Waymark can't reach its database right now.";

// What a failed request was swapping: one item, or the list.
#[derive(Clone, Copy)]
enum Scope {
    Item,
    List,
}

// A failed write: the error page, or for htmx a fragment (`fragment_error`).
fn unavailable(
    hx: &Htmx,
    content: &SiteContent,
    doing: &str,
    err: &sqlx::Error,
    scope: Scope,
) -> Response {
    tracing::error!("{doing}: {err}");
    if hx.fragment() {
        fragment_error(scope)
    } else {
        let body = html! { h1 { "Todos" } p role="alert" { (UNAVAILABLE) } };
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Html(page("Todos", &body, content)),
        )
            .into_response()
    }
}

// The message for htmx, valid where it lands: an item becomes an alert item
// in the list; for the list, the message goes to `#todo-status` instead,
// so the list and a typed draft stay.
fn fragment_error(scope: Scope) -> Response {
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    match scope {
        Scope::Item => {
            let item = html! { li role="alert" { (UNAVAILABLE) } };
            (status, Html(item.into_string())).into_response()
        }
        Scope::List => (
            status,
            [("hx-retarget", "#todo-status"), ("hx-reswap", "innerHTML")],
            Html(UNAVAILABLE),
        )
            .into_response(),
    }
}

// The add form and the list: what an add or a move swaps. `focus` puts the
// cursor in the form (after an add, for the next one; after a refusal);
// otherwise htmx keeps focus on the button pressed, by its id.
fn list(
    todos: &[Todo],
    content: &SiteContent,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: bool,
) -> Markup {
    let today = dates::today();
    html! {
        section id="todos" {
            form method="post" action="/todos"
                hx-post="/todos" hx-target="#todos" hx-swap="outerHTML" {
                (fields("New todo", draft, problem, focus))
                button { "Add" }
            }
            @if todos.is_empty() {
                p { "Nothing to do." }
            } @else {
                // Draggable with JS (assets/todos.js, which loads SortableJS
                // from this URL); the ↑/↓ buttons work without.
                ul data-sortable=(content.asset_href("vendor/sortable.esm.js")) {
                    @for todo in todos { (item(todo, content, today)) }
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
        @if let Some(problem) = problem {
            div id=(format!("{}-error", problem.field)) role="alert" {
                ul { li { (problem.message) } }
            }
        }
        label for="title" { (title_label) }
        input id="title" name="title" value=(draft.title) required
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
fn item(todo: &Todo, content: &SiteContent, today: Date) -> Markup {
    let action = |verb: &str| format!("/todos/{}/{verb}", todo.id);
    let checkbox = format!("done-{}", todo.id);
    html! {
        li id=(format!("todo-{}", todo.id)) data-id=(todo.id) {
            // hx-sync: a second tick while the first is in flight replaces it
            // (safe, as done is set, not toggled), rather than queueing on
            // a form the first answer swaps out, which htmx then drops.
            form method="post" action=(action("done"))
                hx-post=(action("done")) hx-trigger="change" hx-sync="this:replace"
                hx-target="closest li" hx-swap="outerHTML" {
                // autocomplete=off: Firefox restores checkbox states on reload
                // by position, which puts ticks on the wrong rows if the list
                // changed elsewhere.
                input type="checkbox" id=(checkbox) name="done" checked[todo.done]
                    autocomplete="off"
                    aria-describedby=[described_by(todo)];
                noscript { button aria-label=(format!("Save: {}", todo.title)) { "Save" } }
            }
            label for=(checkbox) { (todo.title) }
            @if let Some(place) = &todo.place {
                span id=(format!("place-{}", todo.id)) data-place { "at " (place) }
            }
            @if let Some(due) = &todo.due {
                (due_date(todo.id, due, todo.done, today))
            }
            a href=(format!("/todos/{}/edit", todo.id))
                aria-label=(format!("Edit: {}", todo.title)) {
                (icon(content, "pencil"))
            }
            span data-handle hidden aria-hidden="true" title="Drag to reorder" {
                (icon(content, "grip-vertical"))
            }
            form method="post" action=(action("up"))
                hx-post=(action("up")) hx-target="#todos" hx-swap="outerHTML" {
                button id=(format!("up-{}", todo.id))
                    aria-label=(format!("Move up: {}", todo.title)) {
                    (icon(content, "chevron-up"))
                }
            }
            form method="post" action=(action("down"))
                hx-post=(action("down")) hx-target="#todos" hx-swap="outerHTML" {
                button id=(format!("down-{}", todo.id))
                    aria-label=(format!("Move down: {}", todo.title)) {
                    (icon(content, "chevron-down"))
                }
            }
            form method="post" action=(action("delete"))
                hx-post=(action("delete")) hx-target="#todos" hx-swap="outerHTML" {
                button aria-label=(format!("Delete: {}", todo.title)) {
                    (icon(content, "trash-2"))
                }
            }
        }
    }
}

// What describes a todo's checkbox beside its title: its place and date,
// when it has them, so a screen reader hears them with it.
fn described_by(todo: &Todo) -> Option<String> {
    let ids: Vec<String> = [
        todo.place.as_ref().map(|_| format!("place-{}", todo.id)),
        todo.due.as_ref().map(|_| format!("due-{}", todo.id)),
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
fn due_date(todo_id: i64, due: &str, done: bool, today: Date) -> Markup {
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
        let Err(err) = super::update(&pool, 1, "Milk", None, Some(99)).await else {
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

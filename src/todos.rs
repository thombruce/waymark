// The todo list at /todos: add, mark done, delete, move up or down. Every
// action is a plain form that posts and redirects back (post/redirect/get);
// with htmx, it answers with only what changed: the item, or the list.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{Htmx, SiteContent, page};
use sqlx::SqlitePool;

// Longest accepted title, in characters.
const MAX_TITLE: usize = 200;

#[derive(sqlx::FromRow)]
struct Todo {
    id: i64,
    title: String,
    done: bool,
}

// The add form as submitted. A missing field defaults to empty, so it fails
// validation with a message rather than axum's bare rejection.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    title: String,
}

// GET /todos
pub async fn show(State(pool): State<SqlitePool>, content: SiteContent) -> Response {
    list_page(&pool, &content, StatusCode::OK, "", None, false).await
}

// POST /todos — add to the end of the list.
pub async fn add(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    let title = match validate(&draft) {
        Ok(title) => title,
        Err(problem) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return if hx.fragment() {
                list_fragment(&pool, status, &draft.title, Some(problem), true).await
            } else {
                list_page(&pool, &content, status, &draft.title, Some(problem), true).await
            };
        }
    };
    let inserted = sqlx::query(
        "INSERT INTO todos (title, position)
         VALUES (?, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos))",
    )
    .bind(title)
    .execute(&pool)
    .await;
    if let Err(err) = inserted {
        return unavailable(&hx, &content, "adding a todo", &err);
    }
    if hx.fragment() {
        list_fragment(&pool, StatusCode::OK, "", None, true).await
    } else {
        Redirect::to("/todos").into_response()
    }
}

// POST /todos/{id}/toggle — done, or not done again.
pub async fn toggle(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let toggled = sqlx::query_as::<_, Todo>(
        "UPDATE todos SET done = NOT done WHERE id = ? RETURNING id, title, done",
    )
    .bind(id)
    .fetch_optional(&pool)
    .await;
    match toggled {
        Err(err) => unavailable(&hx, &content, "marking a todo", &err),
        // A todo that's gone (deleted elsewhere) leaves the list.
        Ok(todo) if hx.fragment() => {
            Html(todo.map(|t| item(&t)).unwrap_or_default().into_string()).into_response()
        }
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
    let deleted = sqlx::query("DELETE FROM todos WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await;
    match deleted {
        Err(err) => unavailable(&hx, &content, "deleting a todo", &err),
        // An empty answer: the item's swapped for nothing.
        Ok(_) if hx.fragment() => Html(String::new()).into_response(),
        Ok(_) => Redirect::to("/todos").into_response(),
    }
}

#[derive(Clone, Copy)]
pub enum Direction {
    Up,
    Down,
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
    if let Err(err) = swap_with_neighbour(pool, id, direction).await {
        return unavailable(hx, content, "moving a todo", &err);
    }
    if hx.fragment() {
        list_fragment(pool, StatusCode::OK, "", None, false).await
    } else {
        Redirect::to("/todos").into_response()
    }
}

// Swap positions with the todo just above or below, in one transaction. At
// either end (or for a todo that's gone) nothing moves.
async fn swap_with_neighbour(
    pool: &SqlitePool,
    id: i64,
    direction: Direction,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let Some(position) = sqlx::query_scalar::<_, i64>("SELECT position FROM todos WHERE id = ?")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(());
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
        return Ok(());
    };
    for (todo, to) in [(id, other_position), (other, position)] {
        sqlx::query("UPDATE todos SET position = ? WHERE id = ?")
            .bind(to)
            .bind(todo)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

// The trimmed title, or what's wrong with it.
fn validate(draft: &Draft) -> Result<&str, &'static str> {
    let title = draft.title.trim();
    if title.is_empty() {
        Err("Add a title.")
    } else if title.chars().count() > MAX_TITLE {
        Err("Keep it to 200 characters.")
    } else {
        Ok(title)
    }
}

async fn todos(pool: &SqlitePool) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as("SELECT id, title, done FROM todos ORDER BY position")
        .fetch_all(pool)
        .await
}

async fn list_page(
    pool: &SqlitePool,
    content: &SiteContent,
    status: StatusCode,
    draft: &str,
    problem: Option<&str>,
    focus: bool,
) -> Response {
    match todos(pool).await {
        Ok(todos) => {
            let body = html! { h1 { "Todos" } (list(&todos, draft, problem, focus)) };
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
    status: StatusCode,
    draft: &str,
    problem: Option<&str>,
    focus: bool,
) -> Response {
    match todos(pool).await {
        Ok(todos) => (
            status,
            Html(list(&todos, draft, problem, focus).into_string()),
        )
            .into_response(),
        Err(err) => {
            tracing::error!("reading todos: {err}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html(alert().into_string()),
            )
                .into_response()
        }
    }
}

const UNAVAILABLE: &str = "Waymark can't reach its database right now.";

fn alert() -> Markup {
    html! { p role="alert" { (UNAVAILABLE) } }
}

// A failed write: the error page, or for htmx an alert in place of the target.
fn unavailable(hx: &Htmx, content: &SiteContent, doing: &str, err: &sqlx::Error) -> Response {
    tracing::error!("{doing}: {err}");
    let status = StatusCode::INTERNAL_SERVER_ERROR;
    if hx.fragment() {
        (status, Html(alert().into_string())).into_response()
    } else {
        let body = html! { h1 { "Todos" } (alert()) };
        (status, Html(page("Todos", &body, content))).into_response()
    }
}

// The add form and the list: what an add or a move swaps. `focus` puts the
// cursor in the form (after an add, for the next one; after a refusal);
// otherwise htmx keeps focus on the button pressed, by its id.
fn list(todos: &[Todo], draft: &str, problem: Option<&str>, focus: bool) -> Markup {
    html! {
        section id="todos" {
            form method="post" action="/todos"
                hx-post="/todos" hx-target="#todos" hx-swap="outerHTML" {
                @if let Some(problem) = problem {
                    ul role="alert" { li { (problem) } }
                }
                label for="title" { "New todo" }
                input id="title" name="title" value=(draft) required autofocus[focus]
                    maxlength=(MAX_TITLE) autocomplete="off"
                    aria-invalid=[problem.map(|_| "true")];
                button { "Add" }
            }
            @if todos.is_empty() {
                p { "Nothing to do." }
            } @else {
                ul { @for todo in todos { (item(todo)) } }
            }
        }
    }
}

// One todo: what marking it done swaps. Each button is its own form, so it
// works without JS; htmx swaps the item (done, delete) or the list (moves).
// Buttons have ids so htmx keeps focus on the one pressed across the swap.
fn item(todo: &Todo) -> Markup {
    let action = |verb: &str| format!("/todos/{}/{verb}", todo.id);
    html! {
        li id=(format!("todo-{}", todo.id)) {
            form method="post" action=(action("toggle"))
                hx-post=(action("toggle")) hx-target="closest li" hx-swap="outerHTML" {
                button id=(format!("toggle-{}", todo.id)) aria-pressed=(todo.done)
                    aria-label=(format!("Done: {}", todo.title)) {
                    @if todo.done { "☑" } @else { "☐" }
                }
            }
            " "
            @if todo.done { s { (todo.title) } } @else { (todo.title) }
            " "
            form method="post" action=(action("up"))
                hx-post=(action("up")) hx-target="#todos" hx-swap="outerHTML" {
                button id=(format!("up-{}", todo.id))
                    aria-label=(format!("Move up: {}", todo.title)) { "↑" }
            }
            form method="post" action=(action("down"))
                hx-post=(action("down")) hx-target="#todos" hx-swap="outerHTML" {
                button id=(format!("down-{}", todo.id))
                    aria-label=(format!("Move down: {}", todo.title)) { "↓" }
            }
            form method="post" action=(action("delete"))
                hx-post=(action("delete")) hx-target="closest li" hx-swap="outerHTML" {
                button aria-label=(format!("Delete: {}", todo.title)) { "Delete" }
            }
        }
    }
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{Draft, validate};

    #[test]
    fn titles_are_trimmed_and_bounded() {
        let draft = |title: &str| Draft {
            title: title.to_owned(),
        };
        assert_eq!(validate(&draft("  Milk  ")), Ok("Milk"));
        assert!(validate(&draft("   ")).is_err());
        assert!(validate(&draft(&"x".repeat(200))).is_ok());
        assert!(validate(&draft(&"x".repeat(201))).is_err());
    }
}

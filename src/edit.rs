// Editing a todo: its title and due date, on a page of its own
// (/todos/{id}/edit), reached from the pencil on its row. A plain form that
// saves and returns to the list (boosted with htmx, reloaded without); the
// place for more fields (where) as they come.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use sherwood::{SiteContent, page};
use sqlx::SqlitePool;

use crate::todos::{self, Draft, Refusal};

// GET /todos/{id}/edit
pub async fn form(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match todos::find(&pool, id).await {
        Ok(Some(todo)) => {
            let draft = Draft {
                title: todo.title,
                due: todo.due.unwrap_or_default(),
            };
            edit_page(&content, id, &draft, None, StatusCode::OK)
        }
        Ok(None) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

// POST /todos/{id}/edit: save, then back to the list (post/redirect/get).
// The page's own URL, so after a refusal (shown at the URL posted to) a
// reload or Back gets the page, not a 405.
pub async fn save(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<Draft>,
) -> Response {
    let (title, due) = match todos::check(&draft) {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, Some(refusal), status);
        }
    };
    match todos::update(&pool, id, &title, due).await {
        Ok(true) => Redirect::to("/todos").into_response(),
        Ok(false) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

fn edit_page(
    content: &SiteContent,
    id: i64,
    draft: &Draft,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let body = html! {
        h1 { "Edit todo" }
        form method="post" action=(format!("/todos/{id}/edit")) {
            (todos::fields("Todo", draft, problem, true))
            button { "Save" }
            " "
            a href="/todos" { "Cancel" }
        }
    };
    // "Edit: Milk", so tabs and history entries tell todos apart.
    let title = match draft.title.trim() {
        "" => "Edit todo".to_owned(),
        title => format!("Edit: {title}"),
    };
    (status, Html(page(&title, &body, content))).into_response()
}

// A todo deleted meanwhile (elsewhere, or over SSH).
fn gone(content: &SiteContent) -> Response {
    message(content, StatusCode::NOT_FOUND, "That todo's gone.")
}

fn unavailable(content: &SiteContent, err: &sqlx::Error) -> Response {
    tracing::error!("editing a todo: {err}");
    message(
        content,
        StatusCode::INTERNAL_SERVER_ERROR,
        todos::UNAVAILABLE,
    )
}

fn message(content: &SiteContent, status: StatusCode, text: &str) -> Response {
    let body: Markup = html! {
        h1 { "Edit todo" }
        p role="alert" { (text) }
        p { a href="/todos" { "Back to the list" } }
    };
    (status, Html(page("Edit todo", &body, content))).into_response()
}

// A kind's edit page, /kinds/{id}/edit: renaming and deleting.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::html;
use sherwood::{SiteContent, page};
use sqlx::SqlitePool;

use super::html::edit_page;
use super::model::{Draft, check};
use super::store::{find, remove, rename};
use crate::todos::{self, Refusal};

// GET /kinds/{id}/edit
pub async fn edit(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match find(&pool, id).await {
        Ok(Some(name)) => edit_page(&content, id, &name, None, StatusCode::OK),
        Ok(None) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

// POST /kinds/{id}/edit — rename, then back to the places page.
pub async fn save(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<Draft>,
) -> Response {
    let name = match check(&draft.name, "name") {
        Ok(name) => name,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft.name, Some(refusal), status);
        }
    };
    match rename(&pool, id, &name).await {
        Ok(true) => Redirect::to("/places").into_response(),
        Ok(false) => gone(&content),
        Err(err)
            if err
                .as_database_error()
                .is_some_and(sqlx::error::DatabaseError::is_unique_violation) =>
        {
            let refusal = Refusal {
                field: "name",
                message: "You already have a kind with that name.",
            };
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, id, &draft.name, Some(refusal), status)
        }
        Err(err) => unavailable(&content, &err),
    }
}

// POST /kinds/{id}/delete — places stop being it; its todos stay, without
// a kind (ON DELETE CASCADE and SET NULL).
pub async fn delete(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match remove(&pool, id).await {
        Ok(()) => Redirect::to("/places").into_response(),
        Err(err) => unavailable(&content, &err),
    }
}

fn gone(content: &SiteContent) -> Response {
    message(
        content,
        StatusCode::NOT_FOUND,
        "That kind of place is gone.",
    )
}

fn unavailable(content: &SiteContent, err: &sqlx::Error) -> Response {
    tracing::error!("kinds: {err}");
    message(
        content,
        StatusCode::INTERNAL_SERVER_ERROR,
        todos::UNAVAILABLE,
    )
}

fn message(content: &SiteContent, status: StatusCode, text: &str) -> Response {
    let body = html! {
        h1 { "Kinds of place" }
        p role="alert" { (text) }
        p { a href="/places" { "Back to places" } }
    };
    (status, Html(page("Kinds of place", &body, content))).into_response()
}

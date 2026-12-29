// Kinds of place ("supermarket", "chemist"): a place can be several (set on
// its edit page, where a new one can be named), and a todo can be at a kind,
// meaning any place of it, instead of one place. The places page lists them
// with their places; each has an edit page to rename or delete it.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{SiteContent, page};
use sqlx::{SqliteConnection, SqlitePool};

use crate::todos::{self, Refusal, TextProblem};

#[derive(sqlx::FromRow)]
pub struct Kind {
    pub id: i64,
    pub name: String,
}

// Every kind, by name.
pub async fn all(pool: &SqlitePool) -> Result<Vec<Kind>, sqlx::Error> {
    sqlx::query_as("SELECT id, name FROM kinds ORDER BY name COLLATE NOCASE, id")
        .fetch_all(pool)
        .await
}

// The names of the kinds a place is.
pub async fn names_of(pool: &SqlitePool, place: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT k.name FROM kinds k JOIN place_kinds pk ON pk.kind_id = k.id
         WHERE pk.place_id = ? ORDER BY k.name COLLATE NOCASE",
    )
    .bind(place)
    .fetch_all(pool)
    .await
}

// The kinds a place is.
pub async fn of_place(pool: &SqlitePool, place: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT kind_id FROM place_kinds WHERE place_id = ?")
        .bind(place)
        .fetch_all(pool)
        .await
}

// Each kind with the names of the places that are it (none, for a kind no
// place is yet).
pub async fn with_places(pool: &SqlitePool) -> Result<Vec<(Kind, Vec<String>)>, sqlx::Error> {
    let kinds = all(pool).await?;
    let links: Vec<(i64, String)> = sqlx::query_as(
        "SELECT pk.kind_id, p.name FROM place_kinds pk JOIN places p ON p.id = pk.place_id
         ORDER BY p.name COLLATE NOCASE",
    )
    .fetch_all(pool)
    .await?;
    Ok(kinds
        .into_iter()
        .map(|kind| {
            let places = links
                .iter()
                .filter(|(id, _)| *id == kind.id)
                .map(|(_, name)| name.clone())
                .collect();
            (kind, places)
        })
        .collect())
}

// Make a place exactly these kinds (unknown ids ignored), plus a new one by
// name, created unless a kind already has that name (ignoring case). On the
// caller's transaction, so it saves with the rest of the place or not at all.
pub async fn set_for_place(
    tx: &mut SqliteConnection,
    place: i64,
    kinds: &[i64],
    new: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM place_kinds WHERE place_id = ?")
        .bind(place)
        .execute(&mut *tx)
        .await?;
    for kind in kinds {
        sqlx::query(
            "INSERT OR IGNORE INTO place_kinds (place_id, kind_id) SELECT ?, id FROM kinds WHERE id = ?",
        )
        .bind(place)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(name) = new {
        sqlx::query("INSERT INTO kinds (name) VALUES (?) ON CONFLICT DO NOTHING")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO place_kinds (place_id, kind_id)
             SELECT ?, id FROM kinds WHERE name = ? COLLATE NOCASE",
        )
        .bind(place)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

// A kind's name, cleaned, or why not. `field` is the input it came from.
pub fn check(name: &str, field: &'static str) -> Result<String, Refusal> {
    todos::clean(name).map_err(|problem| Refusal {
        field,
        message: match problem {
            TextProblem::Empty => "Add a name.",
            TextProblem::Control => "Leave out special characters.",
            TextProblem::TooLong => "Keep the name to 200 characters.",
        },
    })
}

// The kinds of place, for the places page: each with its places, linking to
// its edit page.
pub fn section(kinds: &[(Kind, Vec<String>)]) -> Markup {
    html! {
        section aria-labelledby="kinds-heading" {
            h2 id="kinds-heading" { "Kinds of place" }
            @if kinds.is_empty() {
                p { "No kinds yet. Give a place one (\"supermarket\") on its edit page." }
            } @else {
                ul id="kinds" {
                    @for (kind, places) in kinds {
                        li {
                            a href=(format!("/kinds/{}/edit", kind.id)) { (kind.name) }
                            " "
                            span data-kind-places {
                                @if places.is_empty() {
                                    "No places yet."
                                } @else {
                                    (places.join(", "))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    name: String,
}

// GET /kinds/{id}/edit
pub async fn edit(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let found: Result<Option<String>, _> =
        sqlx::query_scalar("SELECT name FROM kinds WHERE id = ?")
            .bind(id)
            .fetch_optional(&pool)
            .await;
    match found {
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
    let saved = sqlx::query("UPDATE kinds SET name = ? WHERE id = ?")
        .bind(name)
        .bind(id)
        .execute(&pool)
        .await;
    match saved {
        Ok(done) if done.rows_affected() > 0 => Redirect::to("/places").into_response(),
        Ok(_) => gone(&content),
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
    let deleted = sqlx::query("DELETE FROM kinds WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await;
    match deleted {
        Ok(_) => Redirect::to("/places").into_response(),
        Err(err) => unavailable(&content, &err),
    }
}

fn edit_page(
    content: &SiteContent,
    id: i64,
    name: &str,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let action = |verb: &str| format!("/kinds/{id}/{verb}");
    let body = html! {
        h1 { "Edit kind of place" }
        form method="post" action=(action("edit")) {
            @if let Some(problem) = problem {
                div id="name-error" role="alert" { (problem.message) }
            }
            label for="name" { "Name" }
            input id="name" name="name" value=(name) required autocomplete="off" autofocus
                aria-invalid=[problem.map(|_| "true")]
                aria-describedby=[problem.map(|_| "name-error")];
            button { "Save" }
            " "
            a href="/places" { "Cancel" }
        }
        form method="post" action=(action("delete")) {
            button aria-describedby="delete-note" { "Delete this kind" }
            " "
            span id="delete-note" { "Places stop being it; its todos stay, without a kind." }
        }
    };
    let title = match name.trim() {
        "" => "Edit kind of place".to_owned(),
        name => format!("Edit: {name}"),
    };
    (status, Html(page(&title, &body, content))).into_response()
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

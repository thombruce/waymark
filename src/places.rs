// Places at /places: named places todos can be at ("Home", "Tesco Kendal"),
// each with an optional address (which a later change geocodes). The page
// adds them and lists them with their todos; each has an edit page, which
// also deletes it (its todos keep going, placeless). A todo's place is set
// on the todo's own edit page.
use std::collections::HashMap;

use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{SiteContent, page};
use sqlx::SqlitePool;

use crate::todos::{self, Refusal, TextProblem, Todo};

#[derive(sqlx::FromRow)]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub address: Option<String>,
}

// A place's form as submitted; an empty address is none.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    name: String,
    address: String,
}

// Every place, by name.
pub async fn all(pool: &SqlitePool) -> Result<Vec<Place>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, address FROM places ORDER BY name COLLATE NOCASE, id")
        .fetch_all(pool)
        .await
}

pub async fn find(pool: &SqlitePool, id: i64) -> Result<Option<Place>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, address FROM places WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

// A name another place has (ignoring case): the unique index refuses it,
// so there's no check-then-insert race.
const DUPLICATE: Refusal = Refusal {
    field: "name",
    message: "You already have a place with that name.",
};

fn is_duplicate(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(sqlx::error::DatabaseError::is_unique_violation)
}

// The name and address, cleaned, or which is wrong and why.
fn check(draft: &Draft) -> Result<(String, Option<String>), Refusal> {
    let name = todos::clean(&draft.name).map_err(|problem| Refusal {
        field: "name",
        message: match problem {
            TextProblem::Empty => "Add a name.",
            TextProblem::Control => "Leave out special characters.",
            TextProblem::TooLong => "Keep the name to 200 characters.",
        },
    })?;
    let address = match todos::clean(&draft.address) {
        Ok(address) => Some(address),
        Err(TextProblem::Empty) => None,
        Err(problem) => {
            return Err(Refusal {
                field: "address",
                message: match problem {
                    TextProblem::TooLong => "Keep the address to 200 characters.",
                    TextProblem::Control | TextProblem::Empty => "Leave out special characters.",
                },
            });
        }
    };
    Ok((name, address))
}

// GET /places
pub async fn show(State(pool): State<SqlitePool>, content: SiteContent) -> Response {
    places_page(&pool, &content, StatusCode::OK, &Draft::default(), None).await
}

// POST /places — add one, then back to the list.
pub async fn add(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    let (name, address) = match check(&draft) {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return places_page(&pool, &content, status, &draft, Some(refusal)).await;
        }
    };
    let added = sqlx::query("INSERT INTO places (name, address) VALUES (?, ?)")
        .bind(name)
        .bind(address)
        .execute(&pool)
        .await;
    match added {
        Ok(_) => Redirect::to("/places").into_response(),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            places_page(&pool, &content, status, &draft, Some(DUPLICATE)).await
        }
        Err(err) => unavailable(&content, &err),
    }
}

// GET /places/{id}/edit
pub async fn edit(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match find(&pool, id).await {
        Ok(Some(place)) => {
            let draft = Draft {
                name: place.name,
                address: place.address.unwrap_or_default(),
            };
            edit_page(&content, id, &draft, None, StatusCode::OK)
        }
        Ok(None) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

// POST /places/{id}/edit — save, then back to the list.
pub async fn save(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<Draft>,
) -> Response {
    let (name, address) = match check(&draft) {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, Some(refusal), status);
        }
    };
    let saved = sqlx::query("UPDATE places SET name = ?, address = ? WHERE id = ?")
        .bind(name)
        .bind(address)
        .bind(id)
        .execute(&pool)
        .await;
    match saved {
        Ok(done) if done.rows_affected() > 0 => Redirect::to("/places").into_response(),
        Ok(_) => gone(&content),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, id, &draft, Some(DUPLICATE), status)
        }
        Err(err) => unavailable(&content, &err),
    }
}

// POST /places/{id}/delete — its todos stay, placeless (ON DELETE SET NULL).
pub async fn delete(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let deleted = sqlx::query("DELETE FROM places WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await;
    match deleted {
        Ok(_) => Redirect::to("/places").into_response(),
        Err(err) => unavailable(&content, &err),
    }
}

async fn places_page(
    pool: &SqlitePool,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
) -> Response {
    let read = async { Ok::<_, sqlx::Error>((all(pool).await?, todos::todos(pool).await?)) };
    let (places, todos) = match read.await {
        Ok(read) => read,
        Err(err) => return unavailable(content, &err),
    };
    let mut at: HashMap<i64, Vec<&Todo>> = HashMap::new();
    for todo in &todos {
        if let Some(place) = todo.place_id {
            at.entry(place).or_default().push(todo);
        }
    }
    let body = html! {
        h1 { "Places" }
        form method="post" action="/places" {
            (fields("New place", draft, problem, problem.is_some()))
            button { "Add" }
        }
        @if places.is_empty() {
            p { "No places yet. Add one, then pick it on a todo's edit page." }
        } @else {
            ul id="places" {
                @for place in &places {
                    li {
                        a href=(format!("/places/{}/edit", place.id)) { (place.name) }
                        @if let Some(address) = &place.address {
                            " " span data-address { (address) }
                        }
                        @if let Some(todos) = at.get(&place.id) {
                            ul {
                                @for todo in todos {
                                    li {
                                        a href=(format!("/todos/{}/edit", todo.id))
                                            data-done[todo.done] { (todo.title) }
                                        // In words, not only struck through.
                                        @if todo.done { " (done)" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    (status, Html(page("Places", &body, content))).into_response()
}

fn edit_page(
    content: &SiteContent,
    id: i64,
    draft: &Draft,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let action = |verb: &str| format!("/places/{id}/{verb}");
    let body = html! {
        h1 { "Edit place" }
        form method="post" action=(action("edit")) {
            (fields("Name", draft, problem, true))
            button { "Save" }
            " "
            a href="/places" { "Cancel" }
        }
        form method="post" action=(action("delete")) {
            button aria-describedby="delete-note" { "Delete this place" }
            " "
            span id="delete-note" { "Its todos stay, without a place." }
        }
    };
    let title = match draft.name.trim() {
        "" => "Edit place".to_owned(),
        name => format!("Edit: {name}"),
    };
    (status, Html(page(&title, &body, content))).into_response()
}

// The name and address inputs, a refusal's field marked, described and
// focused (otherwise, when focusing, the name).
fn fields(name_label: &str, draft: &Draft, problem: Option<Refusal>, focus: bool) -> Markup {
    let refused = |field: &str| problem.filter(|p| p.field == field).map(|p| p.field);
    let focused = |field: &str| focus && problem.map_or("name", |p| p.field) == field;
    html! {
        @if let Some(problem) = problem {
            div id=(format!("{}-error", problem.field)) role="alert" {
                ul { li { (problem.message) } }
            }
        }
        label for="name" { (name_label) }
        input id="name" name="name" value=(draft.name) required autocomplete="off"
            autofocus[focused("name")]
            aria-invalid=[refused("name").map(|_| "true")]
            aria-describedby=[refused("name").map(|f| format!("{f}-error"))];
        label for="address" { "Address (optional)" }
        input id="address" name="address" value=(draft.address) autocomplete="street-address"
            autofocus[focused("address")]
            aria-invalid=[refused("address").map(|_| "true")]
            aria-describedby=[refused("address").map(|f| format!("{f}-error"))];
    }
}

fn gone(content: &SiteContent) -> Response {
    message(content, StatusCode::NOT_FOUND, "That place is gone.")
}

fn unavailable(content: &SiteContent, err: &sqlx::Error) -> Response {
    tracing::error!("places: {err}");
    message(
        content,
        StatusCode::INTERNAL_SERVER_ERROR,
        todos::UNAVAILABLE,
    )
}

fn message(content: &SiteContent, status: StatusCode, text: &str) -> Response {
    let body = html! {
        h1 { "Places" }
        p role="alert" { (text) }
        p { a href="/places" { "Back to places" } }
    };
    (status, Html(page("Places", &body, content))).into_response()
}

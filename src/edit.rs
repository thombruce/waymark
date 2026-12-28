// Editing a todo: its title, due date and place, on a page of its own
// (/todos/{id}/edit), reached from the pencil on its row. A plain form that
// saves and returns to the list (boosted with htmx, reloaded without).
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use sherwood::{SiteContent, page};
use sqlx::SqlitePool;

use crate::places::{self, Place};
use crate::todos::{self, Draft, Refusal};

// GET /todos/{id}/edit
pub async fn form(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read =
        async { Ok::<_, sqlx::Error>((todos::find(&pool, id).await?, places::all(&pool).await?)) };
    match read.await {
        Ok((Some(todo), places)) => {
            let draft = Draft {
                title: todo.title,
                due: todo.due.unwrap_or_default(),
                place: todo.place_id.map(|id| id.to_string()).unwrap_or_default(),
            };
            edit_page(&content, id, &draft, &places, None, StatusCode::OK)
        }
        Ok((None, _)) => gone(&content),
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
    let places = match places::all(&pool).await {
        Ok(places) => places,
        Err(err) => return unavailable(&content, &err),
    };
    // A place from the list, or none.
    let place = match draft.place.trim() {
        "" => Ok(None),
        id => id
            .parse::<i64>()
            .ok()
            .filter(|id| places.iter().any(|place| place.id == *id))
            .map(Some)
            .ok_or(Refusal {
                field: "place",
                message: "Pick a place from the list.",
            }),
    };
    let checked = todos::check(&draft).and_then(|(title, due)| Ok((title, due, place?)));
    let (title, due, place) = match checked {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, &places, Some(refusal), status);
        }
    };
    match todos::update(&pool, id, &title, due, place).await {
        Ok(true) => Redirect::to("/todos").into_response(),
        Ok(false) => gone(&content),
        // The place was deleted after the check above: the foreign key
        // refuses it, so say so as for any place not in the list.
        Err(err) if todos::is_foreign_key_violation(&err) => {
            let places = places::all(&pool).await.unwrap_or_default();
            let refusal = Refusal {
                field: "place",
                message: "Pick a place from the list.",
            };
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, id, &draft, &places, Some(refusal), status)
        }
        Err(err) => unavailable(&content, &err),
    }
}

fn edit_page(
    content: &SiteContent,
    id: i64,
    draft: &Draft,
    places: &[Place],
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let place_refused = problem.filter(|p| p.field == "place");
    let body = html! {
        h1 { "Edit todo" }
        form method="post" action=(format!("/todos/{id}/edit")) {
            (todos::fields("Todo", draft, problem, true))
            label for="place" { "Place (optional)" }
            select id="place" name="place"
                autofocus[place_refused.is_some()]
                aria-invalid=[place_refused.map(|_| "true")]
                aria-describedby=[place_refused.map(|_| "place-error")] {
                option value="" { "No place" }
                @for place in places {
                    @let value = place.id.to_string();
                    option value=(value) selected[draft.place.trim() == value] { (place.name) }
                }
            }
            p { a href="/places" { "Add or change places" } }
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

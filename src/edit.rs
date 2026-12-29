// Editing a todo: its title, due date and place, on a page of its own
// (/todos/{id}/edit), reached from the pencil on its row. A plain form that
// saves and returns to the list (boosted with htmx, reloaded without). A
// todo's page also lists its sub-tasks and adds them; a sub-task's says
// whose it is, and that an empty date or place means its parent's.
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{SiteContent, page};
use sqlx::SqlitePool;

use crate::places::{self, Place};
use crate::todos::{self, Draft, Refusal, Todo};

// `?adding=1`: back from adding a sub-task, so the cursor goes to the next.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Adding {
    adding: String,
}

// GET /todos/{id}/edit[?adding=1]
pub async fn form(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
    Query(query): Query<Adding>,
) -> Response {
    let adding = if query.adding.is_empty() {
        SubForm::Idle
    } else {
        SubForm::Focused
    };
    match read(&pool, id).await {
        Ok(Some((todo, subs, places, titles))) => {
            let draft = Draft {
                title: todo.title.clone(),
                due: todo.due.clone().unwrap_or_default(),
                place: todo.place_id.map(|id| id.to_string()).unwrap_or_default(),
            };
            let shown = Shown {
                todo: &todo,
                subs: &subs,
                places: &places,
                titles: &titles,
                adding,
            };
            edit_page(&content, shown, &draft, None, StatusCode::OK)
        }
        Ok(None) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

// A refused sub-task add from this page: the page again, with the message
// at the sub-task field (its other fields as saved).
pub async fn refused_subtask(
    pool: &SqlitePool,
    content: &SiteContent,
    id: i64,
    title: &str,
    message: &'static str,
) -> Response {
    match read(pool, id).await {
        Ok(Some((todo, subs, places, titles))) => {
            let draft = Draft {
                title: todo.title.clone(),
                due: todo.due.clone().unwrap_or_default(),
                place: todo.place_id.map(|id| id.to_string()).unwrap_or_default(),
            };
            let shown = Shown {
                todo: &todo,
                subs: &subs,
                places: &places,
                titles: &titles,
                adding: SubForm::Refused { title, message },
            };
            edit_page(
                content,
                shown,
                &draft,
                None,
                StatusCode::UNPROCESSABLE_ENTITY,
            )
        }
        Ok(None) => gone(content),
        Err(err) => unavailable(content, &err),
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
    let (todo, subs, places, titles) = match read(&pool, id).await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    };
    let shown = Shown {
        todo: &todo,
        subs: &subs,
        places: &places,
        titles: &titles,
        adding: SubForm::Idle,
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
            return edit_page(&content, shown, &draft, Some(refusal), status);
        }
    };
    match todos::update(&pool, id, &title, due, place).await {
        Ok(true) => Redirect::to(&back_to(&todo)).into_response(),
        Ok(false) => gone(&content),
        // The place was deleted after the check above: the foreign key
        // refuses it, so say so as for any place not in the list.
        Err(err) if todos::is_foreign_key_violation(&err) => {
            let places = places::all(&pool).await.unwrap_or_default();
            let shown = Shown {
                places: &places,
                ..shown
            };
            let refusal = Refusal {
                field: "place",
                message: "Pick a place from the list.",
            };
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, shown, &draft, Some(refusal), status)
        }
        Err(err) => unavailable(&content, &err),
    }
}

// The list, a sub-task's parent open: where saving or cancelling goes.
fn back_to(todo: &Todo) -> String {
    todo.parent_id
        .map_or_else(|| "/todos".to_owned(), |p| format!("/todos?open={p}"))
}

// The todo, its sub-tasks, the places to pick from and the titles to
// suggest; None if it's gone.
async fn read(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<(Todo, Vec<Todo>, Vec<Place>, Vec<String>)>, sqlx::Error> {
    let Some(todo) = todos::find(pool, id).await? else {
        return Ok(None);
    };
    let subs = todos::subtasks(pool, id).await?;
    let places = places::all(pool).await?;
    Ok(Some((todo, subs, places, todos::suggestions(pool).await?)))
}

// What the page shows besides the draft.
#[derive(Clone, Copy)]
struct Shown<'a> {
    todo: &'a Todo,
    subs: &'a [Todo],
    places: &'a [Place],
    // Titles to suggest (`todos::suggestions`).
    titles: &'a [String],
    adding: SubForm<'a>,
}

// The sub-task form: as is, focused (after adding one), or refused.
#[derive(Clone, Copy)]
enum SubForm<'a> {
    Idle,
    Focused,
    Refused {
        title: &'a str,
        message: &'static str,
    },
}

fn edit_page(
    content: &SiteContent,
    shown: Shown<'_>,
    draft: &Draft,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let Shown {
        todo,
        subs,
        places,
        titles,
        adding,
    } = shown;
    let (sub_title, sub_problem) = match adding {
        SubForm::Refused { title, message } => (title, Some(message)),
        _ => ("", None),
    };
    let id = todo.id;
    let back = back_to(todo);
    let place_refused = problem.filter(|p| p.field == "place");
    let parent = todo.parent_id.zip(todo.parent.as_deref());
    let body = html! {
        h1 { "Edit todo" }
        (todos::suggestions_list(titles, false))
        @if let Some((parent_id, parent)) = parent {
            p {
                "A sub-task of "
                a href=(format!("/todos/{parent_id}/edit")) { (parent) }
                ". Leave its date or place empty for the parent's."
            }
        }
        form method="post" action=(format!("/todos/{id}/edit")) {
            // The cursor in the title, unless it's adding sub-tasks.
            (todos::fields("Todo", draft, problem, matches!(adding, SubForm::Idle)))
            label for="place" { "Place (optional)" }
            select id="place" name="place"
                autofocus[place_refused.is_some()]
                aria-invalid=[place_refused.map(|_| "true")]
                aria-describedby=[place_refused.map(|_| "place-error")] {
                option value="" {
                    @match parent {
                        Some((_, parent)) => {
                            "Same as " (parent) " ("
                            (todo.parent_place.as_deref().unwrap_or("no place")) ")"
                        },
                        None => "No place",
                    }
                }
                @for place in places {
                    @let value = place.id.to_string();
                    option value=(value) selected[draft.place.trim() == value] { (place.name) }
                }
            }
            p { a href="/places" { "Add or change places" } }
            button { "Save" }
            " "
            a href=(back) { "Cancel" }
        }
        // A todo's sub-tasks (a sub-task has none: one level).
        @if parent.is_none() {
            section aria-labelledby="subtasks-heading" {
                h2 id="subtasks-heading" { "Sub-tasks" }
                @if !subs.is_empty() {
                    ul {
                        @for sub in subs {
                            li {
                                a href=(format!("/todos/{}/edit", sub.id)) { (sub.title) }
                                @if sub.done { " (done)" }
                            }
                        }
                    }
                }
                form method="post" action=(format!("/todos/{id}/subtasks")) {
                    input type="hidden" name="back" value="edit";
                    @if let Some(message) = sub_problem {
                        div id="subtask-error" role="alert" { (message) }
                    }
                    label for="subtask" { "New sub-task" }
                    input id="subtask" name="title" value=(sub_title) required list="suggestions"
                        maxlength="200"
                        autocomplete="off"
                        autofocus[!matches!(adding, SubForm::Idle)]
                        aria-invalid=[sub_problem.map(|_| "true")]
                        aria-describedby=[sub_problem.map(|_| "subtask-error")];
                    button { "Add" }
                }
            }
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

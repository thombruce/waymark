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

use crate::kinds::{self, Kind};
use crate::places::{self, Place};
use crate::todos::{self, Draft, Refusal, Todo, Where};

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
        Ok(Some(loaded)) => {
            let draft = saved_draft(&loaded.todo);
            edit_page(&content, &loaded, adding, &draft, None, StatusCode::OK)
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
        Ok(Some(loaded)) => {
            let draft = saved_draft(&loaded.todo);
            let adding = SubForm::Refused { title, message };
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(content, &loaded, adding, &draft, None, status)
        }
        Ok(None) => gone(content),
        Err(err) => unavailable(content, &err),
    }
}

// The form as the todo is saved.
fn saved_draft(todo: &Todo) -> Draft {
    let at = match (todo.place_id, todo.kind_id) {
        (Some(place), _) => format!("place:{place}"),
        (None, Some(kind)) => format!("kind:{kind}"),
        (None, None) => String::new(),
    };
    Draft {
        title: todo.title.clone(),
        due: todo.due.clone().unwrap_or_default(),
        place: at,
    }
}

// The picker's value: `place:3`, `kind:2`, or empty for neither; one that
// isn't in the lists is refused.
fn pick(value: &str, loaded: &Loaded) -> Result<Where, Refusal> {
    let refused = Refusal {
        field: "place",
        message: "Pick a place from the list.",
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(Where::Nowhere);
    }
    let (tag, id) = value.split_once(':').ok_or(refused)?;
    let id: i64 = id.parse().map_err(|_| refused)?;
    match tag {
        "place" if loaded.places.iter().any(|place| place.id == id) => Ok(Where::Place(id)),
        "kind" if loaded.kinds.iter().any(|kind| kind.id == id) => Ok(Where::Kind(id)),
        _ => Err(refused),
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
    let loaded = match read(&pool, id).await {
        Ok(Some(loaded)) => loaded,
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    };
    let at = pick(&draft.place, &loaded);
    let checked = todos::check(&draft).and_then(|(title, due)| Ok((title, due, at?)));
    let (title, due, at) = match checked {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(
                &content,
                &loaded,
                SubForm::Idle,
                &draft,
                Some(refusal),
                status,
            );
        }
    };
    match todos::update(&pool, id, &title, due, at).await {
        Ok(true) => Redirect::to(&back_to(&loaded.todo)).into_response(),
        Ok(false) => gone(&content),
        // The place or kind was deleted after the check above: the foreign
        // key refuses it, so say so as for any not in the lists (now read
        // again).
        Err(err) if todos::is_foreign_key_violation(&err) => match read(&pool, id).await {
            Ok(Some(loaded)) => {
                let refusal = Refusal {
                    field: "place",
                    message: "Pick a place from the list.",
                };
                let status = StatusCode::UNPROCESSABLE_ENTITY;
                edit_page(
                    &content,
                    &loaded,
                    SubForm::Idle,
                    &draft,
                    Some(refusal),
                    status,
                )
            }
            Ok(None) => gone(&content),
            Err(err) => unavailable(&content, &err),
        },
        Err(err) => unavailable(&content, &err),
    }
}

// The list, a sub-task's parent open: where saving or cancelling goes.
fn back_to(todo: &Todo) -> String {
    todo.parent_id
        .map_or_else(|| "/todos".to_owned(), |p| format!("/todos?open={p}"))
}

// What the page shows: the todo, its sub-tasks, the places and kinds to
// pick from, and the titles to suggest (`todos::suggestions`).
struct Loaded {
    todo: Todo,
    subs: Vec<Todo>,
    places: Vec<Place>,
    kinds: Vec<Kind>,
    titles: Vec<String>,
}

// None if it's gone.
async fn read(pool: &SqlitePool, id: i64) -> Result<Option<Loaded>, sqlx::Error> {
    let Some(todo) = todos::find(pool, id).await? else {
        return Ok(None);
    };
    Ok(Some(Loaded {
        todo,
        subs: todos::subtasks(pool, id).await?,
        places: places::all(pool).await?,
        kinds: kinds::all(pool).await?,
        titles: todos::suggestions(pool).await?,
    }))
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
    loaded: &Loaded,
    adding: SubForm<'_>,
    draft: &Draft,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let Loaded {
        todo,
        subs,
        places,
        kinds,
        titles,
    } = loaded;
    let (sub_title, sub_problem) = match adding {
        SubForm::Refused { title, message } => (title, Some(message)),
        _ => ("", None),
    };
    let id = todo.id;
    let back = back_to(todo);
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
            (where_picker(todo, places, kinds, draft, problem))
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

// The "Where" picker: no place (for a sub-task, "Same as" its parent's),
// a place, or a kind of place (any place of it).
fn where_picker(
    todo: &Todo,
    places: &[Place],
    kinds: &[Kind],
    draft: &Draft,
    problem: Option<Refusal>,
) -> Markup {
    let place_refused = problem.filter(|p| p.field == "place");
    let parent = todo.parent.as_deref();
    // A sub-task's "same as": its parent's place, kind, or neither.
    let parent_at = todo
        .parent_place
        .clone()
        .or_else(|| todo.parent_kind.as_ref().map(|kind| format!("any {kind}")))
        .unwrap_or_else(|| "no place".to_owned());
    let chosen = draft.place.trim();
    html! {
            // A place, or a kind of place (any place of it), or neither.
            label for="place" { "Where (optional)" }
            select id="place" name="place"
                autofocus[place_refused.is_some()]
                aria-invalid=[place_refused.map(|_| "true")]
                aria-describedby=[place_refused.map(|_| "place-error")] {
                option value="" {
                    @match parent {
                        Some(parent) => { "Same as " (parent) " (" (parent_at) ")" },
                        None => "No place",
                    }
                }
                @if !places.is_empty() {
                    optgroup label="Places" {
                        @for place in places {
                            @let value = format!("place:{}", place.id);
                            option value=(value) selected[chosen == value] { (place.name) }
                        }
                    }
                }
                @if !kinds.is_empty() {
                    optgroup label="Kinds of place" {
                        @for kind in kinds {
                            @let value = format!("kind:{}", kind.id);
                            option value=(value) selected[chosen == value] { "any " (kind.name) }
                        }
                    }
                }
            }
    }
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

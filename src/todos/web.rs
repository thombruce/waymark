// The list's routes at /todos: show, add, done, delete, moves and drags,
// sub-tasks. Plain forms that post and redirect; with htmx, only what
// changed (an item, or the list).

use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::html;
use serde::Deserialize;
use sherwood::{Htmx, SiteContent, page};
use sqlx::SqlitePool;

use super::html::{Focus, item, list, suggestions_list};
use super::model::{Direction, Draft, Open, Refusal, Todo, check};
use super::store::{
    find, insert_subtask_tagged, insert_tagged, next_copy, remove, set_done, set_order, subtasks,
    suggestions, swap_with_neighbour, todos,
};
use crate::dates;

// Which todo's sub-tasks to show open (`?open=17`): where a plain post
// about a sub-task returns to.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Opened {
    // Text, so a bad value is ignored rather than refused.
    pub(super) open: String,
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
    pub(super) done: Option<String>,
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

// The new order after a drag: todo ids, comma-separated, first to last.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Order {
    pub(super) order: String,
    // Whose sub-tasks these are; empty for the list's todos.
    pub(super) parent: String,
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
    pub(super) title: String,
    pub(super) back: String,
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
            return crate::todos::edit::refused_subtask(&pool, &content, id, &draft.title, message)
                .await;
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

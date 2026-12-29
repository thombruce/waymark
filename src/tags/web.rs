// A tag's page, /tags/{name}: its checklist and a form adding a todo
// with the tag.
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::html;
use serde::Deserialize;
use sherwood::{Htmx, SiteContent, page};
use sqlx::SqlitePool;

use super::model::title_and_tags;
use super::store::find;
use crate::checklist;
use crate::todos;

fn page_url(name: &str) -> String {
    format!("/tags/{name}")
}

// `?adding=1`: back from adding one, so the cursor goes to the next.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Again {
    pub(super) adding: String,
}

// GET /tags/{name}[?adding=1] — the tag's todos as a checklist (its
// sub-tasks too, and a tagged todo's sub-tasks), open first, done ones
// sinking; a form to add one with the tag.
pub async fn show(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(name): Path<String>,
    Query(again): Query<Again>,
) -> Response {
    let focus = !again.adding.is_empty();
    tag_page(&pool, &content, &name, StatusCode::OK, "", None, focus).await
}

// The tag's page; `draft` and `problem` a refused add's.
async fn tag_page(
    pool: &SqlitePool,
    content: &SiteContent,
    name: &str,
    status: StatusCode,
    draft: &str,
    problem: Option<&str>,
    focus: bool,
) -> Response {
    let read = async {
        let Some((id, name)) = find(pool, name).await? else {
            return Ok(None);
        };
        Ok::<_, sqlx::Error>(Some((name, todos::tagged(pool, id).await?)))
    };
    let (name, todos) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(content),
        Err(err) => return unavailable(content, &err),
    };
    let url = page_url(&name);
    let body = html! {
        h1 { "+" (name) }
        form method="post" action=(url) {
            @if let Some(problem) = problem {
                div id="title-error" role="alert" { (problem) }
            }
            label for="title" { "New todo +" (name) }
            input id="title" name="title" value=(draft) required maxlength="1000" autocomplete="off"
                autofocus[focus || problem.is_some()]
                aria-invalid=[problem.map(|_| "true")]
                aria-describedby=[problem.map(|_| "title-error")];
            button { "Add" }
        }
        (checklist::section(content, &format!("{url}/tick"), &todos))
    };
    (status, Html(page(&format!("+{name}"), &body, content))).into_response()
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Adding {
    pub(super) title: String,
}

// POST /tags/{name} — a todo with the tag (and any others typed), then back
// to the page, the cursor in the field for the next. Only to a tag that
// exists; a refused title is shown with its message.
pub async fn add_todo(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(name): Path<String>,
    Form(form): Form<Adding>,
) -> Response {
    let name = match find(&pool, &name).await {
        Ok(Some((_, name))) => name,
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    };
    let (title, mut tags) = match title_and_tags(&form.title) {
        Ok(checked) => checked,
        Err(message) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return tag_page(
                &pool,
                &content,
                &name,
                status,
                &form.title,
                Some(message),
                true,
            )
            .await;
        }
    };
    tags.insert(0, name.clone());
    match todos::insert_tagged(&pool, &title, None, &tags).await {
        Ok(_) => Redirect::to(&format!("{}?adding=1", page_url(&name))).into_response(),
        Err(err) => unavailable(&content, &err),
    }
}

// POST /tags/{name}/tick — tick on the tag's checklist.
pub async fn tick(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(name): Path<String>,
    Form(form): Form<checklist::Tick>,
) -> Response {
    // Only on a tag that exists, by its stored name.
    let (id, name) = match find(&pool, &name).await {
        Ok(Some(found)) => found,
        Ok(None) => {
            let back = ("/todos", "Back to the list");
            return checklist::gone(&hx, &content, "There's no such tag.", back);
        }
        Err(err) => return checklist::failed(&hx, &content, &err),
    };
    if let Err(err) = checklist::apply(&pool, &form).await {
        return checklist::failed(&hx, &content, &err);
    }
    if !hx.fragment() {
        return Redirect::to(&page_url(&name)).into_response();
    }
    match todos::tagged(&pool, id).await {
        Ok(todos) => {
            let url = format!("{}/tick", page_url(&name));
            Html(checklist::contents(&content, &url, &todos, None).into_string()).into_response()
        }
        Err(err) => checklist::failed(&hx, &content, &err),
    }
}

fn gone(content: &SiteContent) -> Response {
    message(content, StatusCode::NOT_FOUND, "There's no such tag.")
}

fn unavailable(content: &SiteContent, err: &sqlx::Error) -> Response {
    tracing::error!("tags: {err}");
    message(
        content,
        StatusCode::INTERNAL_SERVER_ERROR,
        todos::UNAVAILABLE,
    )
}

fn message(content: &SiteContent, status: StatusCode, text: &str) -> Response {
    let body = html! {
        h1 { "Tags" }
        p role="alert" { (text) }
        p { a href="/todos" { "Back to the list" } }
    };
    (status, Html(page("Tags", &body, content))).into_response()
}

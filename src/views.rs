// ponytail: nothing deletes tags yet. When something does, it must deal
// with views using them first (refuse, or say so): `view_tags` cascades, so
// a view whose tags all go would quietly show everything.
//
// Saved views at /views: a name, a filter (tags, any of, a todo's todo's
// counting; when it's due) and how done todos show (last, or hidden). Each
// view's page is a checklist of its todos (`checklist`): ticked there, not
// reordered (the order is the list's). Created on /views; each has an edit
// page, which also deletes it.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{Htmx, SiteContent, page};
use sqlx::{SqliteConnection, SqlitePool};
use time::Date;

use crate::todos::{self, Refusal, TextProblem};
use crate::{checklist, dates, tags};

// When a view's todos are due.
const DUES: [(&str, &str); 4] = [
    ("any", "any time"),
    ("soon", "due today or overdue"),
    ("week", "due within a week"),
    ("undated", "without a date"),
];

// How its done todos show.
const DONES: [(&str, &str); 2] = [("sink", "done ones last"), ("hide", "done ones hidden")];

#[derive(sqlx::FromRow)]
struct View {
    id: i64,
    name: String,
    due: String,
    done: String,
}

// "+ski-trip or +gear · due within a week · done ones hidden".
fn summary(view: &View, tags: &[String]) -> String {
    let tags = if tags.is_empty() {
        "everything".to_owned()
    } else {
        tags.iter()
            .map(|tag| format!("+{tag}"))
            .collect::<Vec<_>>()
            .join(" or ")
    };
    let label = |options: &[(&str, &'static str)], value: &str| {
        options
            .iter()
            .find(|(key, _)| *key == value)
            .map_or("", |(_, label)| *label)
    };
    format!(
        "{tags} · {} · {}",
        label(&DUES, &view.due),
        label(&DONES, &view.done)
    )
}

async fn find(pool: &SqlitePool, id: i64) -> Result<Option<View>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, due, done FROM views WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

// A view's tags' names, by name.
async fn tag_names(pool: &SqlitePool, view: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT g.name FROM view_tags vt JOIN tags g ON g.id = vt.tag_id
         WHERE vt.view_id = ? ORDER BY g.name COLLATE NOCASE",
    )
    .bind(view)
    .fetch_all(pool)
    .await
}

// The form as submitted.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    name: String,
    tags: String,
    due: String,
    done: String,
}

// What a draft saves: its name, tags' ids, and settings.
struct Checked {
    name: String,
    tags: Vec<i64>,
    due: &'static str,
    done: &'static str,
}

// The draft checked: a name, existing tags (an unknown one is refused, so a
// typo doesn't make a tag), and settings from the lists.
async fn check(pool: &SqlitePool, draft: &Draft) -> Result<Result<Checked, Refusal>, sqlx::Error> {
    let refuse = |field, message| Ok(Err(Refusal { field, message }));
    let name = match todos::clean(&draft.name) {
        Ok(name) => name,
        Err(TextProblem::Empty) => return refuse("name", "Add a name."),
        Err(TextProblem::Control) => return refuse("name", "Leave out special characters."),
        Err(TextProblem::TooLong) => return refuse("name", "Keep the name to 200 characters."),
    };
    let names = match tags::parse_list(&draft.tags) {
        Ok(names) => names,
        Err(message) => return refuse("tags", message),
    };
    let mut ids = Vec::new();
    for tag in &names {
        let id: Option<i64> =
            sqlx::query_scalar("SELECT id FROM tags WHERE name = ? COLLATE NOCASE")
                .bind(tag)
                .fetch_optional(pool)
                .await?;
        match id {
            Some(id) => ids.push(id),
            None => return refuse("tags", "Use tags you have (a todo's +tags)."),
        }
    }
    let Some(&(due, _)) = DUES.iter().find(|(key, _)| *key == draft.due.trim()) else {
        return refuse("due", "Pick when from the list.");
    };
    let Some(&(done, _)) = DONES.iter().find(|(key, _)| *key == draft.done.trim()) else {
        return refuse("done", "Pick how done ones show from the list.");
    };
    Ok(Ok(Checked {
        name,
        tags: ids,
        due,
        done,
    }))
}

fn is_duplicate(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(sqlx::error::DatabaseError::is_unique_violation)
}

const DUPLICATE: Refusal = Refusal {
    field: "name",
    message: "You already have a view with that name.",
};

// A view's tags, made exactly these.
async fn set_tags(conn: &mut SqliteConnection, view: i64, tags: &[i64]) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM view_tags WHERE view_id = ?")
        .bind(view)
        .execute(&mut *conn)
        .await?;
    for tag in tags {
        sqlx::query("INSERT OR IGNORE INTO view_tags (view_id, tag_id) VALUES (?, ?)")
            .bind(view)
            .bind(tag)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

// GET /views — the views, and a form for a new one.
pub async fn show(State(pool): State<SqlitePool>, content: SiteContent) -> Response {
    let draft = Draft {
        due: "any".to_owned(),
        done: "sink".to_owned(),
        ..Draft::default()
    };
    views_page(&pool, &content, StatusCode::OK, &draft, None).await
}

async fn views_page(
    pool: &SqlitePool,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
) -> Response {
    let read = async {
        let views: Vec<View> = sqlx::query_as(
            "SELECT id, name, due, done FROM views ORDER BY name COLLATE NOCASE, id",
        )
        .fetch_all(pool)
        .await?;
        let mut listed = Vec::new();
        for view in views {
            let tags = tag_names(pool, view.id).await?;
            listed.push((view, tags));
        }
        Ok::<_, sqlx::Error>(listed)
    };
    let views = match read.await {
        Ok(views) => views,
        Err(err) => return unavailable(content, &err),
    };
    let body = html! {
        h1 { "Views" }
        @if views.is_empty() {
            p { "No views yet: save one below, say \"+ski-trip, due within a week\"." }
        } @else {
            ul id="views" {
                @for (view, tags) in &views {
                    li {
                        a href=(format!("/views/{}", view.id)) { (view.name) }
                        " " span data-summary { (summary(view, tags)) }
                    }
                }
            }
        }
        h2 { "New view" }
        form method="post" action="/views" {
            (fields(draft, problem))
            button { "Save" }
        }
    };
    (status, Html(page("Views", &body, content))).into_response()
}

// POST /views — save a new one, then its page.
pub async fn add(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    let checked = match check(&pool, &draft).await {
        Ok(Ok(checked)) => checked,
        Ok(Err(refusal)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return views_page(&pool, &content, status, &draft, Some(refusal)).await;
        }
        Err(err) => return unavailable(&content, &err),
    };
    let saved = async {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let id: i64 =
            sqlx::query_scalar("INSERT INTO views (name, due, done) VALUES (?, ?, ?) RETURNING id")
                .bind(&checked.name)
                .bind(checked.due)
                .bind(checked.done)
                .fetch_one(&mut *tx)
                .await?;
        set_tags(&mut tx, id, &checked.tags).await?;
        tx.commit().await?;
        Ok::<_, sqlx::Error>(id)
    };
    match saved.await {
        Ok(id) => Redirect::to(&format!("/views/{id}")).into_response(),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            views_page(&pool, &content, status, &draft, Some(DUPLICATE)).await
        }
        Err(err) => unavailable(&content, &err),
    }
}

// The view's todos, as its filter says, today.
async fn todos_of(pool: &SqlitePool, view: &View) -> Result<Vec<todos::Todo>, sqlx::Error> {
    let today = dates::today();
    let week_end = Date::from_julian_day(today.to_julian_day().saturating_add(7)).unwrap_or(today);
    todos::in_view(pool, view.id, &view.due, &view.done, today, week_end).await
}

fn tick_url(id: i64) -> String {
    format!("/views/{id}/tick")
}

// GET /views/{id} — the view's todos as a checklist.
pub async fn view(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(view) = find(&pool, id).await? else {
            return Ok(None);
        };
        let tags = tag_names(&pool, id).await?;
        let todos = todos_of(&pool, &view).await?;
        Ok::<_, sqlx::Error>(Some((view, tags, todos)))
    };
    let (view, tags, todos) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    };
    let body = html! {
        h1 { (view.name) }
        p {
            span data-summary { (summary(&view, &tags)) }
            " · "
            a href=(format!("/views/{id}/edit")) { "Edit view" }
        }
        (checklist::section(&content, &tick_url(id), &todos))
    };
    Html(page(&view.name, &body, &content)).into_response()
}

// POST /views/{id}/tick — tick on a view's checklist.
pub async fn tick(
    State(pool): State<SqlitePool>,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(form): Form<checklist::Tick>,
) -> Response {
    let view = match find(&pool, id).await {
        Ok(Some(view)) => view,
        Ok(None) => {
            let back = ("/views", "Back to views");
            return checklist::gone(&hx, &content, "That view is gone.", back);
        }
        Err(err) => return checklist::failed(&hx, &content, &err),
    };
    // Its todos before the tick, in order: if the tick takes one away (done
    // ones hidden), the cursor goes to the next still there (else the one
    // before), not to nowhere.
    let before = match todos_of(&pool, &view).await {
        Ok(todos) => todos.iter().map(|todo| todo.id).collect::<Vec<_>>(),
        Err(err) => return checklist::failed(&hx, &content, &err),
    };
    if let Err(err) = checklist::apply(&pool, &form).await {
        return checklist::failed(&hx, &content, &err);
    }
    if !hx.fragment() {
        return Redirect::to(&format!("/views/{id}")).into_response();
    }
    match todos_of(&pool, &view).await {
        Ok(todos) => {
            let focus = form
                .todo()
                .and_then(|ticked| next_focus(&before, &todos, ticked));
            let list = checklist::contents(&content, &tick_url(id), &todos, focus);
            Html(list.into_string()).into_response()
        }
        Err(err) => checklist::failed(&hx, &content, &err),
    }
}

// Where the cursor goes after `ticked` is ticked: nowhere new if it's still
// listed (its checkbox keeps it); else the next listed after it, else the
// one before.
fn next_focus(before: &[i64], after: &[todos::Todo], ticked: i64) -> Option<i64> {
    let listed = |id: &i64| after.iter().any(|todo| todo.id == *id);
    if listed(&ticked) {
        return None;
    }
    let at = before.iter().position(|id| *id == ticked)?;
    let (earlier, later) = before.split_at(at);
    later
        .iter()
        .find(|id| listed(id))
        .or_else(|| earlier.iter().rev().find(|id| listed(id)))
        .copied()
}

// GET /views/{id}/edit
pub async fn edit(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(view) = find(&pool, id).await? else {
            return Ok(None);
        };
        Ok::<_, sqlx::Error>(Some((view, tag_names(&pool, id).await?)))
    };
    match read.await {
        Ok(Some((view, tags))) => {
            let draft = Draft {
                name: view.name,
                tags: tags.join(" "),
                due: view.due,
                done: view.done,
            };
            edit_page(&content, id, &draft, None, StatusCode::OK)
        }
        Ok(None) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

// POST /views/{id}/edit — save, then its page.
pub async fn save(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<Draft>,
) -> Response {
    // A view that's gone says so, whatever the draft.
    match find(&pool, id).await {
        Ok(Some(_)) => {}
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    }
    let checked = match check(&pool, &draft).await {
        Ok(Ok(checked)) => checked,
        Ok(Err(refusal)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, Some(refusal), status);
        }
        Err(err) => return unavailable(&content, &err),
    };
    let saved = async {
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        let updated = sqlx::query("UPDATE views SET name = ?, due = ?, done = ? WHERE id = ?")
            .bind(&checked.name)
            .bind(checked.due)
            .bind(checked.done)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if updated.rows_affected() == 0 {
            return Ok(false);
        }
        set_tags(&mut tx, id, &checked.tags).await?;
        tx.commit().await?;
        Ok::<_, sqlx::Error>(true)
    };
    match saved.await {
        Ok(true) => Redirect::to(&format!("/views/{id}")).into_response(),
        Ok(false) => gone(&content),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, id, &draft, Some(DUPLICATE), status)
        }
        Err(err) => unavailable(&content, &err),
    }
}

// POST /views/{id}/delete — the view goes; its todos and tags stay.
pub async fn delete(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let deleted = sqlx::query("DELETE FROM views WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await;
    match deleted {
        Ok(_) => Redirect::to("/views").into_response(),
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
    let action = |verb: &str| format!("/views/{id}/{verb}");
    let body = html! {
        h1 { "Edit view" }
        form method="post" action=(action("edit")) {
            (fields(draft, problem))
            button { "Save" }
            " "
            a href=(format!("/views/{id}")) { "Cancel" }
        }
        form method="post" action=(action("delete")) {
            button aria-describedby="delete-note" { "Delete this view" }
            " "
            span id="delete-note" { "Its todos and tags stay." }
        }
    };
    (status, Html(page("Edit view", &body, content))).into_response()
}

// The view's fields: a refusal's message, then name, tags, when and done,
// the refused one marked and focused (else the name, when it's refused).
fn fields(draft: &Draft, problem: Option<Refusal>) -> Markup {
    let marked = |field: &str| {
        let refused = problem.filter(|p| p.field == field);
        (
            refused.is_some(),
            refused.map(|_| "true"),
            refused.map(|p| format!("{}-error", p.field)),
        )
    };
    let (name_focus, name_invalid, name_described) = marked("name");
    let (tags_focus, tags_invalid, tags_described) = marked("tags");
    let (due_focus, due_invalid, due_described) = marked("due");
    let (done_focus, done_invalid, done_described) = marked("done");
    html! {
        @if let Some(problem) = problem {
            div id=(format!("{}-error", problem.field)) role="alert" {
                ul { li { (problem.message) } }
            }
        }
        label for="name" { "Name" }
        input id="name" name="name" value=(draft.name) required autocomplete="off"
            autofocus[name_focus] aria-invalid=[name_invalid] aria-describedby=[name_described];
        label for="tags" { "Tags (optional; any of them, else everything)" }
        input id="tags" name="tags" value=(draft.tags) autocomplete="off" placeholder="ski-trip gear"
            autofocus[tags_focus] aria-invalid=[tags_invalid] aria-describedby=[tags_described];
        label for="due" { "When" }
        select id="due" name="due"
            autofocus[due_focus] aria-invalid=[due_invalid] aria-describedby=[due_described] {
            @for (value, label) in DUES {
                option value=(value) selected[draft.due.trim() == value] { (label) }
            }
        }
        label for="done" { "Done ones" }
        select id="done" name="done"
            autofocus[done_focus] aria-invalid=[done_invalid] aria-describedby=[done_described] {
            @for (value, label) in DONES {
                option value=(value) selected[draft.done.trim() == value] { (label) }
            }
        }
    }
}

fn gone(content: &SiteContent) -> Response {
    message(content, StatusCode::NOT_FOUND, "That view is gone.")
}

fn unavailable(content: &SiteContent, err: &sqlx::Error) -> Response {
    tracing::error!("views: {err}");
    message(
        content,
        StatusCode::INTERNAL_SERVER_ERROR,
        todos::UNAVAILABLE,
    )
}

fn message(content: &SiteContent, status: StatusCode, text: &str) -> Response {
    let body = html! {
        h1 { "Views" }
        p role="alert" { (text) }
        p { a href="/views" { "Back to views" } }
    };
    (status, Html(page("Views", &body, content))).into_response()
}

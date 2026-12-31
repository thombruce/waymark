// Saved views' routes: /views, each view's page, editing and deleting.
use crate::accounts::Owner;
use crate::db::Pool;
use crate::pages::Section;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::html;
use sherwood::{Htmx, SiteContent, page};

use super::html::{edit_page, fields};
use super::model::{Checked, DONES, DUES, DUPLICATE, Draft, is_duplicate, next_focus, summary};
use super::store::{all, insert, remove, update};
use super::store::{find, tag_names, todos_of};
use crate::todos::{self, Refusal, TextProblem};
use crate::{checklist, tags};

// The draft checked: a name, existing tags (an unknown one is refused, so a
// typo doesn't make a tag), and settings from the lists.
async fn check(
    pool: &Pool,
    owner: Owner,
    draft: &Draft,
) -> Result<Result<Checked, Refusal>, crate::db::Error> {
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
        match tags::find(pool, owner, tag).await? {
            Some((id, _)) => ids.push(id),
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

// GET /views — the views, and a form for a new one.
pub async fn show(State(pool): State<Pool>, owner: Owner, content: SiteContent) -> Response {
    let draft = Draft {
        due: "any".to_owned(),
        done: "sink".to_owned(),
        ..Draft::default()
    };
    views_page(&pool, owner, &content, StatusCode::OK, &draft, None).await
}

async fn views_page(
    pool: &Pool,
    owner: Owner,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
) -> Response {
    let views = match all(pool, owner).await {
        Ok(views) => views,
        Err(err) => return SECTION.unavailable(content, &err),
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
                        " " small data-summary { (summary(view, tags)) }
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
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    let checked = match check(&pool, owner, &draft).await {
        Ok(Ok(checked)) => checked,
        Ok(Err(refusal)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return views_page(&pool, owner, &content, status, &draft, Some(refusal)).await;
        }
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    match insert(&pool, owner, &checked).await {
        Ok(id) => Redirect::to(&format!("/views/{id}")).into_response(),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            views_page(&pool, owner, &content, status, &draft, Some(DUPLICATE)).await
        }
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

fn tick_url(id: i64) -> String {
    format!("/views/{id}/tick")
}

// GET /views/{id} — the view's todos as a checklist.
pub async fn view(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(view) = find(&pool, owner, id).await? else {
            return Ok(None);
        };
        let tags = tag_names(&pool, owner, id).await?;
        let todos = todos_of(&pool, owner, &view).await?;
        Ok::<_, crate::db::Error>(Some((view, tags, todos)))
    };
    let (view, tags, todos) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(&content),
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    let body = html! {
        h1 { (view.name) }
        p {
            small data-summary { (summary(&view, &tags)) }
            " · "
            a href=(format!("/views/{id}/edit")) { "Edit view" }
        }
        (checklist::section(&content, &tick_url(id), &todos))
    };
    Html(page(&view.name, &body, &content)).into_response()
}

// POST /views/{id}/tick — tick on a view's checklist.
pub async fn tick(
    State(pool): State<Pool>,
    owner: Owner,
    hx: Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(form): Form<checklist::Tick>,
) -> Response {
    let view = match find(&pool, owner, id).await {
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
    let before = match todos_of(&pool, owner, &view).await {
        Ok(todos) => todos.iter().map(|todo| todo.id).collect::<Vec<_>>(),
        Err(err) => return checklist::failed(&hx, &content, &err),
    };
    if let Err(err) = checklist::apply(&pool, owner, &form).await {
        return checklist::failed(&hx, &content, &err);
    }
    if !hx.fragment() {
        return Redirect::to(&format!("/views/{id}")).into_response();
    }
    match todos_of(&pool, owner, &view).await {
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

// GET /views/{id}/edit
pub async fn edit(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(view) = find(&pool, owner, id).await? else {
            return Ok(None);
        };
        Ok::<_, crate::db::Error>(Some((view, tag_names(&pool, owner, id).await?)))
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
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /views/{id}/edit — save, then its page.
pub async fn save(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<Draft>,
) -> Response {
    // A view that's gone says so, whatever the draft.
    match find(&pool, owner, id).await {
        Ok(Some(_)) => {}
        Ok(None) => return gone(&content),
        Err(err) => return SECTION.unavailable(&content, &err),
    }
    let checked = match check(&pool, owner, &draft).await {
        Ok(Ok(checked)) => checked,
        Ok(Err(refusal)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, Some(refusal), status);
        }
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    match update(&pool, owner, id, &checked).await {
        Ok(true) => Redirect::to(&format!("/views/{id}")).into_response(),
        Ok(false) => gone(&content),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, id, &draft, Some(DUPLICATE), status)
        }
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /views/{id}/delete — the view goes; its todos and tags stay.
pub async fn delete(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match remove(&pool, owner, id).await {
        Ok(()) => Redirect::to("/views").into_response(),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

const SECTION: Section = Section {
    heading: "Views",
    back: ("/views", "Back to views"),
    log: "views",
};

fn gone(content: &SiteContent) -> Response {
    SECTION.message(content, StatusCode::NOT_FOUND, "That view is gone.")
}

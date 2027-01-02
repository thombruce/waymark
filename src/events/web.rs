// Events' routes: /events (the list, adding), each event's page, editing
// and deleting.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::html;
use sherwood::{SiteContent, page};
use time::Date;

use super::html::{details, fields, row};
use super::model::{Draft, Event, check};
use super::store::{all, find, insert, remove, update};
use crate::accounts::{self, Owner};
use crate::dates;
use crate::db::Pool;
use crate::pages::Section;
use crate::places::{self, Place};
use crate::todos;
use crate::todos::Refusal;

const SECTION: Section = Section {
    heading: "Events",
    back: ("/events", "Back to events"),
    log: "events",
};

fn gone(content: &SiteContent) -> Response {
    SECTION.message(content, StatusCode::NOT_FOUND, "That event is gone.")
}

// GET /events: what's coming up (by when it next is; one under way
// counts), what's past, and a form for a new one.
pub async fn show(State(pool): State<Pool>, owner: Owner, content: SiteContent) -> Response {
    let draft = Draft {
        repeat_every: "1".to_owned(),
        ..Draft::default()
    };
    events_page(&pool, owner, &content, StatusCode::OK, &draft, None).await
}

async fn events_page(
    pool: &Pool,
    owner: Owner,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
) -> Response {
    let read = async {
        Ok::<_, crate::db::Error>((
            all(pool, owner).await?,
            places::all(pool, owner).await?,
            accounts::currency(pool, owner).await?,
        ))
    };
    let (events, places, currency) = match read.await {
        Ok(read) => read,
        Err(err) => return SECTION.unavailable(content, &err),
    };
    let today = dates::today();
    // Each one's next occurrence, worked out once: coming up if it has one.
    let (coming, past): (Vec<_>, Vec<_>) = events
        .iter()
        .rev()
        .map(|event| (event.next(today), event))
        .partition(|(next, _)| next.is_some());
    let mut coming: Vec<(Date, &Event)> = coming
        .into_iter()
        .filter_map(|(next, event)| Some((next?, event)))
        .collect();
    coming.sort_by_key(|(next, event)| (*next, event.id));
    let body = html! {
        h1 { "Events" }
        @if events.is_empty() {
            p { "No events yet: add one below, a birthday, say, or a trip." }
        }
        @if !coming.is_empty() {
            h2 { "Coming up" }
            ul id="coming" {
                @for (next, event) in &coming {
                    (row(event, *next, today))
                }
            }
        }
        @if !past.is_empty() {
            h2 { "Past" }
            ul id="past" {
                @for (_, event) in &past {
                    (row(event, event.starts, today))
                }
            }
        }
        h2 { "New event" }
        form method="post" action="/events" {
            (fields(draft, problem, &places, &currency))
            button { "Save" }
        }
    };
    (status, Html(page("Events", &body, content))).into_response()
}

// The draft checked against the account's places, its amount in the
// account's currency.
fn checked(
    draft: &Draft,
    places: &[Place],
    currency: &str,
) -> Result<super::model::Checked, Refusal> {
    let ids: Vec<i64> = places.iter().map(|place| place.id).collect();
    check(draft, &ids, currency)
}

// POST /events: save a new one, then its page.
pub async fn add(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    let read = async {
        Ok::<_, crate::db::Error>((
            places::all(&pool, owner).await?,
            accounts::currency(&pool, owner).await?,
        ))
    };
    let (places, currency) = match read.await {
        Ok(read) => read,
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    let event = match checked(&draft, &places, &currency) {
        Ok(event) => event,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return events_page(&pool, owner, &content, status, &draft, Some(refusal)).await;
        }
    };
    match insert(&pool, owner, &event).await {
        Ok(id) => Redirect::to(&format!("/events/{id}")).into_response(),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// GET /events/{id}: when it next is (or was), how it repeats, where, and
// its todos (sub-tasks of a todo for it too).
pub async fn here(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(event) = find(&pool, owner, id).await? else {
            return Ok(None);
        };
        Ok::<_, crate::db::Error>(Some((event, todos::for_event(&pool, owner, id).await?)))
    };
    let (event, todos) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(&content),
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    let today = dates::today();
    let start = event.next(today).unwrap_or(event.starts);
    let body = html! {
        h1 { (event.title) }
        p {
            (details(&event, start, today))
            " · " a href=(format!("/events/{id}/edit")) { "Edit event" }
        }
        h2 { "Todos" }
        @if todos.is_empty() {
            p { "None yet: pick this event on a todo's edit page." }
        } @else {
            ul id="event-todos" {
                @for todo in &todos {
                    li {
                        a href=(format!("/todos/{}/edit", todo.id)) {
                            @if todo.done { s { (todo.label()) } } @else { (todo.label()) }
                        }
                        @if todo.done { " (done)" }
                        @if let Some(money) = todo.money() {
                            " " small data-amount { (money) }
                        }
                    }
                }
            }
        }
    };
    Html(page(&event.title, &body, &content)).into_response()
}

#[allow(clippy::too_many_arguments)]
fn edit_page(
    content: &SiteContent,
    id: i64,
    draft: &Draft,
    places: &[Place],
    currency: &str,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let action = |verb: &str| format!("/events/{id}/{verb}");
    let body = html! {
        h1 { "Edit event" }
        form method="post" action=(action("edit")) {
            (fields(draft, problem, places, currency))
            button { "Save" }
            " "
            a href=(format!("/events/{id}")) { "Cancel" }
        }
        form method="post" action=(action("delete")) {
            button { "Delete this event" }
        }
    };
    (status, Html(page("Edit event", &body, content))).into_response()
}

// GET /events/{id}/edit
pub async fn edit(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(event) = find(&pool, owner, id).await? else {
            return Ok(None);
        };
        Ok::<_, crate::db::Error>(Some((event, places::all(&pool, owner).await?)))
    };
    match read.await {
        Ok(Some((event, places))) => edit_page(
            &content,
            id,
            &Draft::of(&event),
            &places,
            &event.currency,
            None,
            StatusCode::OK,
        ),
        Ok(None) => gone(&content),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /events/{id}/edit: save, then its page.
pub async fn save(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(draft): Form<Draft>,
) -> Response {
    let read = async {
        let Some(event) = find(&pool, owner, id).await? else {
            return Ok(None);
        };
        Ok::<_, crate::db::Error>(Some((event.currency, places::all(&pool, owner).await?)))
    };
    let (currency, places) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(&content),
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    let event = match checked(&draft, &places, &currency) {
        Ok(event) => event,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(
                &content,
                id,
                &draft,
                &places,
                &currency,
                Some(refusal),
                status,
            );
        }
    };
    match update(&pool, owner, id, &event).await {
        Ok(true) => Redirect::to(&format!("/events/{id}")).into_response(),
        Ok(false) => gone(&content),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /events/{id}/delete: the event goes.
pub async fn delete(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match remove(&pool, owner, id).await {
        Ok(()) => Redirect::to("/events").into_response(),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

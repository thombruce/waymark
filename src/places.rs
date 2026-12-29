// Places at /places: named places todos can be at ("Home", "Tesco Kendal"),
// each with an optional address, located on saving (`geocode`): one match
// is stored, several are offered to pick from ("Which one?"), none leaves
// the place off the map. The page adds them and lists them with their
// todos; each has an edit page, which also deletes it (its todos keep going,
// placeless). A todo's place is set on the todo's own edit page.
use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Extension, Form};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{SiteContent, page};
use sqlx::SqlitePool;

use crate::geocode::{self, Found, Geocoder};
use crate::kinds::{self, Kind};
use crate::todos::{self, Refusal, TextProblem, Todo};
use time::Date;

#[derive(sqlx::FromRow)]
pub struct Place {
    pub id: i64,
    pub name: String,
    pub address: Option<String>,
    // Where it is, once located.
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

// A place's form as submitted; an empty address is none.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    name: String,
    address: String,
    // The edit page's: the kinds ticked, and a new one's name (empty for
    // none). Read from the form's pairs, as `kinds` repeats.
    #[serde(skip)]
    kinds: Vec<i64>,
    #[serde(skip)]
    new_kind: String,
}

impl Draft {
    fn from_pairs(pairs: Vec<(String, String)>) -> Self {
        let mut draft = Self::default();
        for (key, value) in pairs {
            match key.as_str() {
                "name" => draft.name = value,
                "address" => draft.address = value,
                "kinds" => draft.kinds.extend(value.trim().parse::<i64>().ok()),
                "new_kind" => draft.new_kind = value,
                _ => {}
            }
        }
        draft
    }
}

// Every place, by name.
pub async fn all(pool: &SqlitePool) -> Result<Vec<Place>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, name, address, lat, lon FROM places ORDER BY name COLLATE NOCASE, id",
    )
    .fetch_all(pool)
    .await
}

pub async fn find(pool: &SqlitePool, id: i64) -> Result<Option<Place>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, address, lat, lon FROM places WHERE id = ?")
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
    let added: Result<i64, _> =
        sqlx::query_scalar("INSERT INTO places (name, address) VALUES (?, ?) RETURNING id")
            .bind(&name)
            .bind(&address)
            .fetch_one(&pool)
            .await;
    match added {
        Ok(id) if address.is_some() => Redirect::to(&locate_url(id)).into_response(),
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
    let read = async {
        let place = find(&pool, id).await?;
        let kinds = (kinds::all(&pool).await?, kinds::of_place(&pool, id).await?);
        Ok::<_, sqlx::Error>((place, kinds))
    };
    match read.await {
        Ok((Some(place), (all_kinds, its_kinds))) => {
            let draft = Draft {
                name: place.name,
                address: place.address.unwrap_or_default(),
                kinds: its_kinds,
                new_kind: String::new(),
            };
            edit_page(&content, id, &draft, &all_kinds, None, StatusCode::OK)
        }
        Ok((None, _)) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

// POST /places/{id}/edit — save, then back to the list.
pub async fn save(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    let draft = Draft::from_pairs(pairs);
    let all_kinds = match kinds::all(&pool).await {
        Ok(all_kinds) => all_kinds,
        Err(err) => return unavailable(&content, &err),
    };
    // A new kind's name, if one's given.
    let new_kind = match draft.new_kind.trim() {
        "" => Ok(None),
        name => kinds::check(name, "new_kind").map(Some),
    };
    let (name, address, new_kind) = match check(&draft).and_then(|(n, a)| Ok((n, a, new_kind?))) {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, &all_kinds, Some(refusal), status);
        }
    };
    // A new address forgets the old point (the right-hand sides read the
    // row as it was); RETURNING says whether it's still located.
    // The place and its kinds together, or neither.
    let mut tx = match pool.begin_with("BEGIN IMMEDIATE").await {
        Ok(tx) => tx,
        Err(err) => return unavailable(&content, &err),
    };
    let saved: Result<Option<Option<f64>>, _> = sqlx::query_scalar(
        "UPDATE places SET name = ?1, address = ?2,
             lat = CASE WHEN address IS ?2 THEN lat END,
             lon = CASE WHEN address IS ?2 THEN lon END
         WHERE id = ?3 RETURNING lat",
    )
    .bind(&name)
    .bind(&address)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await;
    let located = match saved {
        Ok(Some(lat)) => lat.is_some(),
        Ok(None) => return gone(&content),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, &all_kinds, Some(DUPLICATE), status);
        }
        Err(err) => return unavailable(&content, &err),
    };
    let kinds = kinds::set_for_place(&mut tx, id, &draft.kinds, new_kind.as_deref()).await;
    if let Err(err) = match kinds {
        Ok(()) => tx.commit().await,
        Err(err) => Err(err),
    } {
        return unavailable(&content, &err);
    }
    // An address not yet located (new, or not found before): try; else
    // back to the place's page.
    if address.is_some() && !located {
        Redirect::to(&locate_url(id)).into_response()
    } else {
        Redirect::to(&page_url(id)).into_response()
    }
}

// A place's own page, where locating it (after an add or an edit) ends.
fn page_url(id: i64) -> String {
    format!("/places/{id}")
}

fn locate_url(id: i64) -> String {
    format!("/places/{id}/locate")
}

// GET /places/{id}/locate, where saving a place with an address not yet
// located redirects (so a reload, without JS, searches again rather than
// re-posting the form): one match is stored, several are offered ("Which
// one?"), none (or a geocoder that failed or is off) leaves it off the map,
// said on the list. A place already located, or without an address, goes
// straight back: the stored point is the cache.
pub async fn locate(
    State(pool): State<SqlitePool>,
    Extension(geocoder): Extension<Option<Geocoder>>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let place = match find(&pool, id).await {
        Ok(Some(place)) => place,
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    };
    let (Some(geocoder), Some(address), None) = (geocoder, place.address.as_deref(), place.lat)
    else {
        return Redirect::to(&page_url(id)).into_response();
    };
    let found = match geocoder.search(address).await {
        Ok(found) => found,
        Err(err) => {
            // Without the URL, which holds the address.
            tracing::warn!("geocoding place {id}: {}", err.without_url());
            Vec::new()
        }
    };
    match found.as_slice() {
        [one] => match set_point(&pool, id, Some((one.lat, one.lon))).await {
            Ok(_) => Redirect::to(&page_url(id)).into_response(),
            Err(err) => unavailable(&content, &err),
        },
        [] => Redirect::to(&page_url(id)).into_response(),
        several => which_one(&content, id, &place.name, address, several),
    }
}

// False if the place is gone.
async fn set_point(
    pool: &SqlitePool,
    id: i64,
    point: Option<(f64, f64)>,
) -> Result<bool, sqlx::Error> {
    sqlx::query("UPDATE places SET lat = ?, lon = ? WHERE id = ?")
        .bind(point.map(|(lat, _)| lat))
        .bind(point.map(|(_, lon)| lon))
        .bind(id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected() > 0)
}

// "Which one?": the matches as radio buttons, each carrying its point and a
// link to see it on OpenStreetMap (a new tab, so the choice stays open:
// matches can differ only by postcode), and "None of these". The place is
// already saved, so leaving is harmless.
fn which_one(
    content: &SiteContent,
    id: i64,
    name: &str,
    address: &str,
    found: &[Found],
) -> Response {
    let body = html! {
        h1 { "Which one?" }
        form method="post" action=(locate_url(id)) {
            fieldset id="which" {
                legend { "Several places match “" (address) "”. Which is " (name) "?" }
                @for (n, found) in found.iter().enumerate() {
                    @let radio = format!("pick-{n}");
                    div {
                        input type="radio" id=(radio) name="pick"
                            value=(format!("{},{}", found.lat, found.lon)) required;
                        label for=(radio) { (found.name) }
                        a href=(osm(found.lat, found.lon)) target="_blank" rel="noopener"
                            aria-label=(format!("Map of {}, in a new tab", found.name)) {
                            "Map" span aria-hidden="true" { " ↗" }
                        }
                    }
                }
                div {
                    input type="radio" id="pick-none" name="pick" value="";
                    label for="pick-none" { "None of these (leave it off the map)" }
                }
            }
            button { "Save" }
        }
        (credit())
    };
    Html(page("Which one?", &body, content)).into_response()
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Pick {
    // `lat,lon` from the list, or empty for none of these.
    pick: String,
}

// POST /places/{id}/locate — the match picked (or none), then back to the
// list.
pub async fn pick(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(pick): Form<Pick>,
) -> Response {
    let point = if pick.pick.is_empty() {
        None
    } else {
        let point = pick.pick.split_once(',');
        let Some(point) = point.and_then(|(lat, lon)| geocode::point(lat, lon)) else {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return message(&content, status, "That isn't a point on the map.");
        };
        Some(point)
    };
    match set_point(&pool, id, point).await {
        Ok(true) => Redirect::to(&page_url(id)).into_response(),
        Ok(false) => gone(&content),
        Err(err) => unavailable(&content, &err),
    }
}

// A point on OpenStreetMap's own map, marked.
fn osm(lat: f64, lon: f64) -> String {
    format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map=17/{lat}/{lon}")
}

// The geocoded data's credit, as its licence asks wherever it's shown.
fn credit() -> Markup {
    html! {
        p data-credit {
            small {
                "Addresses located with Nominatim. Data © "
                a href="https://www.openstreetmap.org/copyright" { "OpenStreetMap contributors" }
                ", ODbL."
            }
        }
    }
}

// GET /places/{id} — the place, and everything that can be done there (the
// shopping list): its todos and its kinds', open first, done ones sinking.
pub async fn here(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(place) = find(&pool, id).await? else {
            return Ok(None);
        };
        let kinds = kinds::names_of(&pool, id).await?;
        Ok::<_, sqlx::Error>(Some((place, kinds, todos::at_place(&pool, id).await?)))
    };
    let (place, kinds, todos) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(&content),
        Err(err) => return unavailable(&content, &err),
    };
    let body = html! {
        h1 { (place.name) }
        p {
            @if let Some(address) = &place.address {
                span data-address { (address) }
                @match (place.lat, place.lon) {
                    (Some(lat), Some(lon)) => {
                        " · " a href=(osm(lat, lon)) aria-label=(format!("Map of {}", place.name)) { "Map" }
                    },
                    _ => { " · " span data-unlocated { "Not found on the map" } },
                }
                " · "
            }
            a href=(format!("/places/{id}/edit")) { "Edit place" }
        }
        @if !kinds.is_empty() {
            p data-kinds { "Kinds: " (kinds.join(", ")) }
        }
        h2 { "Everything here" }
        // Where a failed tick's message goes, outside the checklist.
        div id="here-status" role="alert" {}
        // Ticks are posted from here, one at a time in order (`queue all`:
        // each waits for the one before), each answer swapping the contents
        // (the section kept, so the queue is). So the last answer to land
        // is the newest, however slow the connection.
        section id="here"
            hx-post=(format!("/places/{id}/tick")) hx-trigger="change" hx-target="this"
            hx-swap="innerHTML" hx-sync="this:queue all"
            // An object literal: htmx wraps anything else in braces.
            hx-vals="js:{todo: event.target.dataset.todo, done: event.target.checked ? 'on' : ''}" {
            (checklist(&content, id, &todos))
        }
        // Geocoded data shown: credited.
        @if place.address.is_some() { (credit()) }
    };
    Html(page(&place.name, &body, &content)).into_response()
}

// The place's checklist, the contents of `section#here` (what a tick swaps): each todo with, under it, its
// sub-tasks that are here too (a sub-task here whose todo isn't stands on
// its own, labelled with it). Open ones first, done ones sinking, at each
// level.
fn checklist(content: &SiteContent, place: i64, todos: &[Todo]) -> Markup {
    let today = crate::dates::today();
    let here: std::collections::HashSet<i64> = todos.iter().map(|t| t.id).collect();
    let top = sinking(
        todos
            .iter()
            .filter(|t| t.parent_id.is_none_or(|parent| !here.contains(&parent)))
            .collect(),
    );
    html! {
        @if top.is_empty() {
            p { "Nothing to do here." }
        } @else {
            ul {
                @for todo in top {
                    @let subs = sinking(todos.iter().filter(|t| t.parent_id == Some(todo.id)).collect());
                    (row(content, place, todo, &subs, false, today))
                }
            }
        }
    }
}

// Open ones first, done ones after, each in list order (a stable sort).
fn sinking(mut todos: Vec<&Todo>) -> Vec<&Todo> {
    todos.sort_by_key(|todo| todo.done);
    todos
}

// One checklist row: a checkbox (ticked here, the checklist answers), the
// title, why it's here when it's by a kind, when it's due, and an edit
// link; its sub-tasks under it.
fn row(
    content: &SiteContent,
    place: i64,
    todo: &Todo,
    subs: &[&Todo],
    nested: bool,
    today: Date,
) -> Markup {
    let action = format!("/places/{place}/tick");
    let checkbox = format!("here-done-{}", todo.id);
    // Its kind and date describe the checkbox, as on the list.
    let via = format!("here-via-{}", todo.id);
    let described: Vec<String> = [
        todo.effective_kind().map(|_| via.clone()),
        todo.effective_due
            .as_ref()
            .map(|_| format!("due-{}", todo.id)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let described = (!described.is_empty()).then(|| described.join(" "));
    // On its own here (not under its todo), a sub-task says whose it is.
    let title = if !nested && todo.parent_id.is_some() {
        todo.label()
    } else {
        todo.title.clone()
    };
    html! {
        li {
            // Without JS, this form posts the tick; with it, the checklist
            // does (`section#here`), from the checkbox's change.
            form method="post" action=(action) {
                input type="hidden" name="todo" value=(todo.id);
                input type="checkbox" id=(checkbox) name="done" checked[todo.done]
                    data-todo=(todo.id) autocomplete="off" aria-describedby=[described];
                noscript { button aria-label=(format!("Save: {title}")) { "Save" } }
            }
            label for=(checkbox) { (title) }
            @if let Some(kind) = todo.effective_kind() {
                " " span id=(via) data-via { "any " (kind) }
            }
            @if let Some(due) = &todo.effective_due {
                " " (todos::due_date(todo.id, due, todo.done, today))
            }
            a href=(format!("/todos/{}/edit", todo.id)) aria-label=(format!("Edit: {title}")) {
                (todos::icon(content, "pencil"))
            }
            @if !subs.is_empty() {
                ul {
                    @for sub in subs { (row(content, place, sub, &[], true, today)) }
                }
            }
        }
    }
}

// The checkbox as submitted: present when ticked.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Tick {
    todo: String,
    // `on` when ticked; absent (the form) or empty (htmx's) when not.
    done: Option<String>,
}

// POST /places/{id}/tick (`todo`, and `done` when ticked) — tick on a
// place's checklist; htmx gets the checklist's contents again (re-sorted),
// a plain post the page.
pub async fn tick(
    State(pool): State<SqlitePool>,
    hx: sherwood::Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(form): Form<Tick>,
) -> Response {
    // For htmx, a failure goes to the status line, the checklist kept.
    let failed = |err: &sqlx::Error| {
        if hx.fragment() {
            tracing::error!("ticking at a place: {err}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                [("hx-retarget", "#here-status"), ("hx-reswap", "innerHTML")],
                Html(todos::UNAVAILABLE),
            )
                .into_response()
        } else {
            unavailable(&content, err)
        }
    };
    // Not a todo's id: nothing to tick; the checklist as it is.
    if let Ok(todo) = form.todo.trim().parse::<i64>()
        && let Err(err) =
            todos::set_done(&pool, todo, form.done.is_some_and(|d| !d.is_empty())).await
    {
        return failed(&err);
    }
    if !hx.fragment() {
        return Redirect::to(&page_url(id)).into_response();
    }
    match todos::at_place(&pool, id).await {
        Ok(todos) => Html(checklist(&content, id, &todos).into_string()).into_response(),
        Err(err) => failed(&err),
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
    let read = async {
        let places = all(pool).await?;
        let todos = todos::todos(pool).await?;
        Ok::<_, sqlx::Error>((places, todos, kinds::with_places(pool).await?))
    };
    let (places, todos, kinds) = match read.await {
        Ok(read) => read,
        Err(err) => return unavailable(content, &err),
    };
    let mut at: HashMap<i64, Vec<&Todo>> = HashMap::new();
    for todo in &todos {
        // Sub-tasks by their own place or their parent's, as on the map.
        if let Some(place) = todo.effective_place_id {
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
                        a href=(format!("/places/{}", place.id)) { (place.name) }
                        @if let Some(address) = &place.address {
                            " " span data-address { (address) }
                            @match (place.lat, place.lon) {
                                (Some(lat), Some(lon)) => {
                                    " "
                                    a href=(osm(lat, lon))
                                        aria-label=(format!("Map of {}", place.name)) { "Map" }
                                },
                                _ => {
                                    " " span data-unlocated { "· Not found on the map; edit it to try again." }
                                },
                            }
                        }
                        @if let Some(todos) = at.get(&place.id) {
                            ul {
                                @for todo in todos {
                                    li {
                                        a href=(format!("/todos/{}/edit", todo.id))
                                            data-done[todo.done] { (todo.label()) }
                                        // In words, not only struck through.
                                        @if todo.done { " (done)" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            (kinds::section(&kinds))
            (credit())
        }
    };
    (status, Html(page("Places", &body, content))).into_response()
}

fn edit_page(
    content: &SiteContent,
    id: i64,
    draft: &Draft,
    all_kinds: &[Kind],
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let action = |verb: &str| format!("/places/{id}/{verb}");
    let new_refused = problem.filter(|p| p.field == "new_kind");
    let body = html! {
        h1 { "Edit place" }
        form method="post" action=(action("edit")) {
            (fields("Name", draft, problem, new_refused.is_none()))
            // What kinds of place it is ("supermarket"), so todos at a kind
            // count here.
            fieldset {
                legend { "Kinds (optional)" }
                @for kind in all_kinds {
                    @let input = format!("kind-{}", kind.id);
                    div {
                        input type="checkbox" id=(input) name="kinds" value=(kind.id)
                            checked[draft.kinds.contains(&kind.id)];
                        label for=(input) { (kind.name) }
                    }
                }
                @if let Some(problem) = new_refused {
                    div id="new_kind-error" role="alert" { ul { li { (problem.message) } } }
                }
                label for="new_kind" { "New kind" }
                input id="new_kind" name="new_kind" value=(draft.new_kind) autocomplete="off"
                    placeholder="supermarket"
                    autofocus[new_refused.is_some()]
                    aria-invalid=[new_refused.map(|_| "true")]
                    aria-describedby=[new_refused.map(|_| "new_kind-error")];
            }
            button { "Save" }
            " "
            a href=(format!("/places/{id}")) { "Cancel" }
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
        // A new kind's is shown at its own field, in the kinds fieldset.
        @if let Some(problem) = problem.filter(|p| p.field != "new_kind") {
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

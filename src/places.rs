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
use crate::todos::{self, Refusal, TextProblem, Todo};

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
    // A new address forgets the old point (the right-hand sides read the
    // row as it was); RETURNING says whether it's still located.
    let saved: Result<Option<Option<f64>>, _> = sqlx::query_scalar(
        "UPDATE places SET name = ?1, address = ?2,
             lat = CASE WHEN address IS ?2 THEN lat END,
             lon = CASE WHEN address IS ?2 THEN lon END
         WHERE id = ?3 RETURNING lat",
    )
    .bind(&name)
    .bind(&address)
    .bind(id)
    .fetch_optional(&pool)
    .await;
    match saved {
        // An address not yet located (new, or not found before): try.
        Ok(Some(None)) if address.is_some() => Redirect::to(&locate_url(id)).into_response(),
        Ok(Some(_)) => Redirect::to("/places").into_response(),
        Ok(None) => gone(&content),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(&content, id, &draft, Some(DUPLICATE), status)
        }
        Err(err) => unavailable(&content, &err),
    }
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
        return Redirect::to("/places").into_response();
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
            Ok(_) => Redirect::to("/places").into_response(),
            Err(err) => unavailable(&content, &err),
        },
        [] => Redirect::to("/places").into_response(),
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
        Ok(true) => Redirect::to("/places").into_response(),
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
                        a href=(format!("/places/{}/edit", place.id)) { (place.name) }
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
            (credit())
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

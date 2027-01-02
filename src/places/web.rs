// Places' routes: /places (the list and adding), each place's page (its
// checklist), editing, deleting, and locating (geocoding) a place.
use std::collections::HashMap;

use crate::accounts::Owner;
use crate::db::Pool;
use crate::pages::Section;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Extension, Form};
use maud::html;
use sherwood::{SiteContent, page};

use super::html::{credit, edit_page, fields, osm, which_one};
use super::kinds;
use super::model::{DUPLICATE, Draft, Pick, check, is_duplicate};
use super::store::{all, find, set_point};
use super::store::{insert, remove, update};
use crate::checklist;
use crate::places::geocode::{self, Geocoder};
use crate::todos::{self, Refusal, Todo};

// GET /places
pub async fn show(State(pool): State<Pool>, owner: Owner, content: SiteContent) -> Response {
    places_page(
        &pool,
        owner,
        &content,
        StatusCode::OK,
        &Draft::default(),
        None,
    )
    .await
}

// POST /places — add one, then back to the list.
pub async fn add(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Form(draft): Form<Draft>,
) -> Response {
    let (name, address) = match check(&draft) {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return places_page(&pool, owner, &content, status, &draft, Some(refusal)).await;
        }
    };
    match insert(&pool, owner, &name, address.as_deref()).await {
        Ok(id) if address.is_some() => Redirect::to(&locate_url(id)).into_response(),
        Ok(_) => Redirect::to("/places").into_response(),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            places_page(&pool, owner, &content, status, &draft, Some(DUPLICATE)).await
        }
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// GET /places/{id}/edit
pub async fn edit(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let place = find(&pool, owner, id).await?;
        let kinds = (
            kinds::all(&pool, owner).await?,
            kinds::of_place(&pool, owner, id).await?,
        );
        Ok::<_, crate::db::Error>((place, kinds))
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
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /places/{id}/edit — save, then back to the list.
pub async fn save(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    let draft = Draft::from_pairs(pairs);
    let all_kinds = match kinds::all(&pool, owner).await {
        Ok(all_kinds) => all_kinds,
        Err(err) => return SECTION.unavailable(&content, &err),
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
    let saved = update(
        &pool,
        owner,
        id,
        &name,
        address.as_deref(),
        &draft.kinds,
        new_kind.as_deref(),
    );
    let located = match saved.await {
        Ok(Some(located)) => located,
        Ok(None) => return gone(&content),
        Err(err) if is_duplicate(&err) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(&content, id, &draft, &all_kinds, Some(DUPLICATE), status);
        }
        Err(err) => return SECTION.unavailable(&content, &err),
    };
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

pub(super) fn locate_url(id: i64) -> String {
    format!("/places/{id}/locate")
}

// GET /places/{id}/locate, where saving a place with an address not yet
// located redirects (so a reload, without JS, searches again rather than
// re-posting the form): one match is stored, several are offered ("Which
// one?"), none (or a geocoder that failed or is off) leaves it off the map,
// said on the list. A place already located, or without an address, goes
// straight back: the stored point is the cache.
pub async fn locate(
    State(pool): State<Pool>,
    owner: Owner,
    Extension(geocoder): Extension<Option<Geocoder>>,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let place = match find(&pool, owner, id).await {
        Ok(Some(place)) => place,
        Ok(None) => return gone(&content),
        Err(err) => return SECTION.unavailable(&content, &err),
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
        [one] => match set_point(&pool, owner, id, address, Some((one.lat, one.lon))).await {
            Ok(_) => Redirect::to(&page_url(id)).into_response(),
            Err(err) => SECTION.unavailable(&content, &err),
        },
        [] => Redirect::to(&page_url(id)).into_response(),
        several => which_one(&content, id, &place.name, address, several),
    }
}

// POST /places/{id}/locate — the match picked (or none), then back to the
// place's page.
pub async fn pick(
    State(pool): State<Pool>,
    owner: Owner,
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
            return SECTION.message(&content, status, "That isn't a point on the map.");
        };
        Some(point)
    };
    // Stored, or not, as the list wasn't for its address now (changed
    // since, or the field missing or altered): either way, its page, which
    // shows where it is. ponytail: a stale answer goes back quietly; a line
    // saying the list was for an old address, if that ever confuses.
    match set_point(&pool, owner, id, &pick.address, point).await {
        Ok(Some(_)) => Redirect::to(&page_url(id)).into_response(),
        Ok(None) => gone(&content),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// GET /places/{id} — the place, and everything that can be done there (the
// shopping list): its todos and its kinds', open first, done ones sinking.
pub async fn here(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let Some(place) = find(&pool, owner, id).await? else {
            return Ok(None);
        };
        let kinds = kinds::names_of(&pool, owner, id).await?;
        Ok::<_, crate::db::Error>(Some((
            place,
            kinds,
            todos::at_place(&pool, owner, id).await?,
        )))
    };
    let (place, kinds, todos) = match read.await {
        Ok(Some(read)) => read,
        Ok(None) => return gone(&content),
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    let body = html! {
        h1 { (place.name) }
        p {
            @if let Some(address) = &place.address {
                small data-address { (address) }
                @match (place.lat, place.lon) {
                    (Some(lat), Some(lon)) => {
                        " · " a href=(osm(lat, lon)) aria-label=(format!("Map of {}", place.name)) { "Map" }
                    },
                    _ => { " · " small data-unlocated { "Not found on the map" } },
                }
                " · "
            }
            a href=(format!("/places/{id}/edit")) { "Edit place" }
        }
        @if !kinds.is_empty() {
            p data-kinds { "Kinds: " (kinds.join(", ")) }
        }
        h2 { "Everything here" }
        (checklist::section(&content, &checklist::Here { place: id, kinds: &kinds }, &todos))
        // Geocoded data shown: credited.
        @if place.address.is_some() { (credit()) }
    };
    Html(page(&place.name, &body, &content)).into_response()
}

// POST /places/{id}/tick — tick on a place's checklist; htmx gets its
// contents again (re-sorted), a plain post the page.
pub async fn tick(
    State(pool): State<Pool>,
    owner: Owner,
    hx: sherwood::Htmx,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(form): Form<checklist::Tick>,
) -> Response {
    if let Err(err) = checklist::apply(&pool, owner, &form).await {
        return checklist::failed(&hx, &content, &err);
    }
    if !hx.fragment() {
        return Redirect::to(&page_url(id)).into_response();
    }
    let read = async {
        let kinds = kinds::names_of(&pool, owner, id).await?;
        Ok::<_, crate::db::Error>((kinds, todos::at_place(&pool, owner, id).await?))
    };
    match read.await {
        Ok((kinds, todos)) => {
            let here = checklist::Here {
                place: id,
                kinds: &kinds,
            };
            let contents = checklist::contents(&content, &here, &todos, form.todo(), form.open());
            Html(contents.into_string()).into_response()
        }
        Err(err) => checklist::failed(&hx, &content, &err),
    }
}

// POST /places/{id}/delete — its todos stay, without it (their links to it
// cascade).
pub async fn delete(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match remove(&pool, owner, id).await {
        Ok(()) => Redirect::to("/places").into_response(),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

async fn places_page(
    pool: &Pool,
    owner: Owner,
    content: &SiteContent,
    status: StatusCode,
    draft: &Draft,
    problem: Option<Refusal>,
) -> Response {
    let read = async {
        let places = all(pool, owner).await?;
        let todos = todos::todos(pool, owner).await?;
        Ok::<_, crate::db::Error>((places, todos, kinds::with_places(pool, owner).await?))
    };
    let (places, todos, kinds) = match read.await {
        Ok(read) => read,
        Err(err) => return SECTION.unavailable(content, &err),
    };
    let mut at: HashMap<i64, Vec<&Todo>> = HashMap::new();
    for todo in &todos {
        // Sub-tasks by their own places or their parent's, as on the map.
        for place in &todo.effective_place_ids {
            at.entry(*place).or_default().push(todo);
        }
    }
    let body = html! {
        h1 { "Places" }
        form method="post" action="/places" {
            (fields("New place", draft, problem, false))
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
                            " " small data-address { (address) }
                            @match (place.lat, place.lon) {
                                (Some(lat), Some(lon)) => {
                                    " "
                                    a href=(osm(lat, lon))
                                        aria-label=(format!("Map of {}", place.name)) { "Map" }
                                },
                                _ => {
                                    " " small data-unlocated { "· Not found on the map; edit it to try again." }
                                },
                            }
                        }
                        @if let Some(todos) = at.get(&place.id) {
                            ul {
                                @for todo in todos {
                                    li {
                                        a href=(format!("/todos/{}/edit", todo.id)) {
                                            @if todo.done { s { (todo.label()) } } @else { (todo.label()) }
                                        }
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

const SECTION: Section = Section {
    heading: "Places",
    back: ("/places", "Back to places"),
    log: "places",
};

fn gone(content: &SiteContent) -> Response {
    SECTION.message(content, StatusCode::NOT_FOUND, "That place is gone.")
}

// Places' markup: the edit page, the fields, "Which one?", map links and
// the map data's credit.

use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
use sherwood::{SiteContent, page};

use super::model::Draft;
use super::web::locate_url;
use crate::places::geocode::Found;
use crate::places::kinds::Kind;
use crate::todos::Refusal;

// "Which one?": the matches as radio buttons, each carrying its point and a
// link to see it on OpenStreetMap (a new tab, so the choice stays open:
// matches can differ only by postcode), and "None of these". The place is
// already saved, so leaving is harmless.
pub(super) fn which_one(
    content: &SiteContent,
    id: i64,
    name: &str,
    address: &str,
    found: &[Found],
) -> Response {
    let body = html! {
        h1 { "Which one?" }
        form method="post" action=(locate_url(id)) {
            input type="hidden" name="address" value=(address);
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

// A point on OpenStreetMap's own map, marked.
pub(super) fn osm(lat: f64, lon: f64) -> String {
    format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map=17/{lat}/{lon}")
}

// The geocoded data's credit, as its licence asks wherever it's shown.
pub(super) fn credit() -> Markup {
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

pub(super) fn edit_page(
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
pub(super) fn fields(
    name_label: &str,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: bool,
) -> Markup {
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

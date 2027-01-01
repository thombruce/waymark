// The map's page at /map.
use crate::accounts::Owner;
use crate::db::Pool;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{SiteContent, page};
use time::Date;

use super::model::{When, bounds, pins, span};
use crate::todos::TodoAtPlace;
use crate::{calendar, dates, todos};

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Day {
    // `2026-12-30`; anything else (or nothing) is today.
    day: String,
}

// GET /map[?day=2026-12-30]
pub async fn show(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Query(query): Query<Day>,
) -> Response {
    let today = dates::today();
    let day = dates::parse(query.day.trim()).unwrap_or(today);
    match todos::at_located_places(&pool, owner).await {
        Ok(stops) => {
            Html(page("Map", &map(&content, &stops, day, today), &content)).into_response()
        }
        Err(err) => {
            tracing::error!("reading the map: {err}");
            // In #map-day, so a step that fails (htmx swaps just that) shows
            // it in place of the list.
            let body = html! {
                h1 { "Map" }
                div id="map-day" { p role="alert" { (todos::UNAVAILABLE) } }
            };
            let page = page("Map", &body, &content);
            (StatusCode::INTERNAL_SERVER_ERROR, Html(page)).into_response()
        }
    }
}

fn map(content: &SiteContent, stops: &[TodoAtPlace], day: Date, today: Date) -> Markup {
    let span = span(stops, day, today);
    let link = |date: Date| format!("/map?day={date}");
    let swap = "#map-day";
    html! {
        h1 { "Map" }
        // Without JS, a plain GET; with it, htmx swaps just the day's list.
        form id="day-form" method="get" action="/map"
            hx-get="/map" hx-select=(swap) hx-target=(swap) hx-swap="outerHTML"
            hx-replace-url="true" hx-sync="this:replace" {
            label for="day" { "Day" }
            input type="date" id="day" name="day" value=(day) required;
            // Scrubbing through the days, shown by assets/map.js. No name:
            // it sets the date, which is what's sent.
            input type="range" id="day-slider" aria-label="Scrub through days" hidden
                min="0" max=(span.last) value=(span.offset);
            button { "Show" }
        }
        @if let Some(bounds) = bounds(stops) {
            div id="map" class="wide" hidden data-bounds=(bounds)
                data-leaflet=(content.asset_href("vendor/leaflet.js"))
                data-leaflet-css=(content.asset_href("vendor/leaflet.css")) {}
        }
        // What the slider found, said after each step (by assets/map.js).
        div id="map-status" role="status" {}
        div id="map-day" data-day=(day) data-from=(span.from) data-last=(span.last)
            data-offset=(span.offset) {
            // Ids, so htmx gives the link used its focus back after the swap.
            // `show:none`: boosted links otherwise scroll the list to the
            // top, the map off screen.
            nav aria-label="Days" hx-select=(swap) hx-target=(swap)
                hx-swap="outerHTML show:none" hx-replace-url="true" {
                ul {
                    // No days before year 1 (dates start there).
                    @if let Some(previous) = day.previous_day().filter(|date| date.year() >= 1) {
                        li {
                            a id="day-previous" href=(link(previous)) rel="prev" {
                                span aria-hidden="true" { "← " } (calendar::day_name(previous, today))
                            }
                        }
                    }
                    // Always there, so focus has somewhere to stay.
                    li {
                        a id="day-today" href="/map"
                            aria-current=[(day == today).then_some("date")] { "Today" }
                    }
                    @if let Some(next) = day.next_day() {
                        li {
                            a id="day-next" href=(link(next)) rel="next" {
                                (calendar::day_name(next, today)) span aria-hidden="true" { " →" }
                            }
                        }
                    }
                }
            }
            h2 id="map-heading" {
                (calendar::day_name(day, today))
                @if day == today { ", today" }
            }
            @let pins = pins(stops, day, today);
            @if pins.is_empty() {
                p { "Nothing at a place this day." }
            } @else {
                ul id="map-places" {
                    @for pin in &pins {
                        li data-lat=(pin.lat) data-lon=(pin.lon) data-when=(pin.when.attr()) {
                            strong { (pin.name) }
                            ul {
                                @for (stop, when) in &pin.todos {
                                    li {
                                        a href=(format!("/todos/{}/edit", stop.todo_id)) { (stop.title) }
                                        " "
                                        small data-when=(when.attr()) { (when_label(stop, *when, today)) }
                                        // Why it's here: any supermarket.
                                        @if let Some(kinds) = crate::todos::where_label(&[], &stop.via) {
                                            " " small data-via { (kinds) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        script type="module" src=(content.asset_href("map.js")) {}
    }
}

// "30 Dec", "28 Dec, overdue" or "any time".
fn when_label(stop: &TodoAtPlace, when: When, today: Date) -> String {
    let date = stop.due;
    match (date, when) {
        (Some(date), When::Overdue) => format!("{}, overdue", dates::label(date, today)),
        (Some(date), _) => dates::label(date, today),
        (None, _) => "any time".to_owned(),
    }
}

// The map at /map: the places with open todos on a day, as a list that
// works without JS (`?day=2026-12-30`, a date form and previous/next links)
// and, with it, as pins on a Leaflet map above (assets/map.js, drawing them
// from the list). A day shows the todos due that day (today also the
// overdue ones) and, always, those with no date. Done todos, and places not
// located, aren't on it. The slider steps through days by submitting the
// form, which htmx answers by swapping the list (#map-day), so the rule for
// what shows lives only here.
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};
use sherwood::{SiteContent, page};
use sqlx::SqlitePool;
use time::Date;

use crate::todos::is_history;
use crate::{calendar, dates, todos};

// An open todo at a located place.
#[derive(sqlx::FromRow)]
struct Stop {
    todo_id: i64,
    title: String,
    due: Option<String>,
    place_id: i64,
    place: String,
    lat: f64,
    lon: f64,
    // The kind of place it's here as ("supermarket"), when it's at a kind.
    via: Option<String>,
}

// When a todo shows, as the list and the pins mark it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum When {
    // No date: every day.
    Any,
    Due,
    Overdue,
}

impl When {
    const fn attr(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Due => "due",
            Self::Overdue => "overdue",
        }
    }
}

// Whether a todo due `due` shows on `day`, and how: on its day (overdue if
// that's past), overdue also on today, or undated (always).
fn shows(due: Option<&str>, day: Date, today: Date) -> Option<When> {
    match due.and_then(dates::parse) {
        None => Some(When::Any),
        Some(due) if due == day && due < today => Some(When::Overdue),
        Some(due) if due == day => Some(When::Due),
        Some(due) if day == today && due < today => Some(When::Overdue),
        Some(_) => None,
    }
}

// ponytail: every open, placed todo, read whole into the page. Past a few
// hundred places, fetch by viewport and time instead (a JSON route; the
// plan's "Map at scale").
async fn stops(pool: &SqlitePool) -> Result<Vec<Stop>, sqlx::Error> {
    sqlx::query_as(concat!(
        // A sub-task at its own place or kind and date, else its parent's,
        // and labelled with its parent: "Milk (Pick up groceries)". At a
        // kind, it's at every place of that kind (one row each).
        "SELECT t.id AS todo_id,
                CASE WHEN pt.title IS NULL THEN t.title ELSE t.title || ' (' || pt.title || ')' END
                    AS title,
                COALESCE(t.due, pt.due) AS due, p.id AS place_id, p.name AS place, p.lat, p.lon,
                k.name AS via
         FROM todos t LEFT JOIN todos pt ON pt.id = t.parent_id
             LEFT JOIN kinds k ON k.id = CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL
                 THEN pt.kind_id ELSE t.kind_id END
             JOIN places p ON p.id = CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL
                     THEN pt.place_id ELSE t.place_id END
                 OR p.id IN (SELECT place_id FROM place_kinds WHERE kind_id = k.id)
         WHERE NOT t.done AND p.lat IS NOT NULL AND p.lon IS NOT NULL
             -- Not a sub-task left open under a repeating todo's history.
             AND NOT (pt.id IS NOT NULL AND ",
        is_history!("pt"),
        ") ORDER BY p.name COLLATE NOCASE, p.id, COALESCE(t.due, pt.due) IS NULL,
             COALESCE(t.due, pt.due), COALESCE(pt.position, t.position),
             t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .fetch_all(pool)
    .await
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Day {
    // `2026-12-30`; anything else (or nothing) is today.
    day: String,
}

// GET /map[?day=2026-12-30]
pub async fn show(
    State(pool): State<SqlitePool>,
    content: SiteContent,
    Query(query): Query<Day>,
) -> Response {
    let today = dates::today();
    let day = dates::parse(query.day.trim()).unwrap_or(today);
    match stops(&pool).await {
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

// The days the slider spans: from today (or the day shown, if earlier) to
// the last due date (or the day shown, if later), and the day's place in it.
struct Span {
    from: Date,
    last: i32,
    offset: i32,
}

fn span(stops: &[Stop], day: Date, today: Date) -> Span {
    let from = day.min(today);
    let latest = stops
        .iter()
        .filter_map(|stop| stop.due.as_deref().and_then(dates::parse))
        .fold(day.max(today), Date::max);
    let days = |date: Date| {
        date.to_julian_day()
            .checked_sub(from.to_julian_day())
            .unwrap_or(0)
    };
    Span {
        from,
        last: days(latest),
        offset: days(day),
    }
}

// `south,west,north,east` around every pin, any day, so the view stays put
// while scrubbing; None with no pins.
fn bounds(stops: &[Stop]) -> Option<String> {
    let first = stops.first()?;
    let (s, w, n, e) = stops.iter().fold(
        (first.lat, first.lon, first.lat, first.lon),
        |(s, w, n, e), stop| {
            (
                s.min(stop.lat),
                w.min(stop.lon),
                n.max(stop.lat),
                e.max(stop.lon),
            )
        },
    );
    Some(format!("{s},{w},{n},{e}"))
}

// A place on a day: where, its todos showing, and how urgent the most
// urgent is (overdue, due, any time), which colours its pin.
struct Pin<'a> {
    id: i64,
    name: &'a str,
    lat: f64,
    lon: f64,
    when: When,
    todos: Vec<(&'a Stop, When)>,
}

// The day's pins; `stops` come grouped by place.
fn pins(stops: &[Stop], day: Date, today: Date) -> Vec<Pin<'_>> {
    let mut pins: Vec<Pin> = Vec::new();
    for stop in stops {
        let Some(when) = shows(stop.due.as_deref(), day, today) else {
            continue;
        };
        match pins.last_mut() {
            Some(pin) if pin.id == stop.place_id => {
                pin.when = pin.when.max(when);
                pin.todos.push((stop, when));
            }
            _ => pins.push(Pin {
                id: stop.place_id,
                name: &stop.place,
                lat: stop.lat,
                lon: stop.lon,
                when,
                todos: vec![(stop, when)],
            }),
        }
    }
    pins
}

fn map(content: &SiteContent, stops: &[Stop], day: Date, today: Date) -> Markup {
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
                                        span data-when=(when.attr()) { (when_label(stop, *when, today)) }
                                        // Why it's here: any supermarket.
                                        @if let Some(kind) = &stop.via {
                                            " " span data-via { "any " (kind) }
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
fn when_label(stop: &Stop, when: When, today: Date) -> String {
    let date = stop.due.as_deref().and_then(dates::parse);
    match (date, when) {
        (Some(date), When::Overdue) => format!("{}, overdue", dates::label(date, today)),
        (Some(date), _) => dates::label(date, today),
        (None, _) => "any time".to_owned(),
    }
}

// The map over SSH: the places on it with all their open todos, by place
// (a screen holds no state to step through days with; the web does that).
pub async fn text(pool: SqlitePool) -> Result<Text<'static>, sqlx::Error> {
    let today = dates::today();
    let stops = stops(&pool).await?;
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut lines = vec![
        Line::styled("Map", bold),
        Line::styled(
            "Open todos at places on the map.",
            Style::default().add_modifier(Modifier::DIM),
        ),
    ];
    if stops.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from("No open todos at places on the map."));
    }
    let mut place = None;
    for stop in &stops {
        if place != Some(stop.place_id) {
            place = Some(stop.place_id);
            lines.push(Line::default());
            lines.push(Line::styled(stop.place.clone(), bold));
        }
        let when = match stop.due.as_deref().and_then(dates::parse) {
            Some(due) if due < today => format!("{}, overdue", dates::label(due, today)),
            Some(due) => dates::label(due, today),
            None => "any time".to_owned(),
        };
        let via = stop
            .via
            .as_ref()
            .map_or_else(String::new, |kind| format!(" · any {kind}"));
        lines.push(Line::from(format!(
            "  #{} ☐ {} · {when}{via}",
            stop.todo_id, stop.title
        )));
    }
    Ok(Text::from(lines))
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{When, shows};
    use crate::dates::parse;

    #[test]
    fn a_day_shows_its_todos_overdue_ones_today_and_undated_always() -> Result<(), &'static str> {
        let today = parse("2026-12-28").ok_or("date")?;
        let tomorrow = parse("2026-12-29").ok_or("date")?;
        assert_eq!(shows(None, today, today), Some(When::Any));
        assert_eq!(shows(None, tomorrow, today), Some(When::Any));
        assert_eq!(shows(Some("2026-12-28"), today, today), Some(When::Due));
        assert_eq!(shows(Some("2026-12-29"), today, today), None);
        assert_eq!(shows(Some("2026-12-29"), tomorrow, today), Some(When::Due));
        // Overdue: on today only.
        assert_eq!(shows(Some("2026-12-20"), today, today), Some(When::Overdue));
        assert_eq!(shows(Some("2026-12-20"), tomorrow, today), None);
        // On its own day, past: overdue too.
        let past = parse("2026-12-20").ok_or("date")?;
        assert_eq!(shows(Some("2026-12-20"), past, today), Some(When::Overdue));
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_lists_places_with_their_open_todos()
    -> Result<(), Box<dyn std::error::Error>> {
        let pool = crate::connect("sqlite::memory:").await?;
        sqlx::query(
            "INSERT INTO places (name, lat, lon) VALUES ('Tesco', 54.3, -2.7), ('Nowhere', NULL, NULL)",
        )
        .execute(&pool)
        .await?;
        crate::todos::insert(&pool, "Milk", None).await?;
        crate::todos::insert(&pool, "Bread", None).await?;
        crate::todos::insert(&pool, "Lost", None).await?;
        sqlx::query("UPDATE todos SET place_id = CASE id WHEN 3 THEN 2 ELSE 1 END")
            .execute(&pool)
            .await?;
        sqlx::query("UPDATE todos SET done = 1 WHERE id = 2")
            .execute(&pool)
            .await?;
        let text = super::text(pool).await?;
        let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            lines,
            [
                "Map",
                "Open todos at places on the map.",
                "",
                "Tesco",
                "  #1 ☐ Milk · any time"
            ]
        );
        Ok(())
    }
}

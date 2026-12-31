// Events' markup: the list's rows, an event's details, and the fields.
use maud::{Markup, html};
use time::Date;

use super::model::{Draft, Event};
use crate::places::Place;
use crate::todos::Refusal;
use crate::todos::repeat::Unit;

// An event in a list: its title (its page), when it next is, how it
// repeats, where.
pub(super) fn row(event: &Event, start: Date, today: Date) -> Markup {
    html! {
        li {
            a href=(format!("/events/{}", event.id)) { (event.title) }
            " " (details(event, start, today))
        }
    }
}

// When (from `start`), how it repeats, and where.
pub(super) fn details(event: &Event, start: Date, today: Date) -> Markup {
    html! {
        span data-when { time datetime=(start) { (event.when(start, today)) } }
        @if let Some(rule) = event.repeat() {
            " " span data-repeat { "↻ " (rule.label()) }
        }
        @if let (Some(id), Some(place)) = (event.place_id, &event.place) {
            " " span data-place { "at " a href=(format!("/places/{id}")) { (place) } }
        }
    }
}

// The event's fields: a refusal's message, then title, dates, how it
// repeats and where, the refused one marked and focused.
pub(super) fn fields(draft: &Draft, problem: Option<Refusal>, places: &[Place]) -> Markup {
    let marked = |field: &str| {
        let refused = problem.filter(|p| p.field == field);
        (
            refused.is_some(),
            refused.map(|_| "true"),
            refused.map(|p| crate::form::error_id(p.field)),
        )
    };
    let (title_focus, title_invalid, title_described) = marked("title");
    let (starts_focus, starts_invalid, starts_described) = marked("starts");
    let (ends_focus, ends_invalid, ends_described) = marked("ends");
    let (unit_focus, unit_invalid, unit_described) = marked("repeat_unit");
    let (every_focus, every_invalid, every_described) = marked("repeat_every");
    let (place_focus, place_invalid, place_described) = marked("place");
    let unit = draft.repeat_unit.trim();
    html! {
        @if let Some(problem) = problem {
            (crate::form::error(problem.field, problem.message))
        }
        label for="title" { "Title" }
        input id="title" name="title" value=(draft.title) required autocomplete="off"
            placeholder="Mum's birthday"
            autofocus[title_focus] aria-invalid=[title_invalid] aria-describedby=[title_described];
        label for="starts" { "Starts" }
        input id="starts" name="starts" type="date" value=(draft.starts) required
            autofocus[starts_focus] aria-invalid=[starts_invalid] aria-describedby=[starts_described];
        label for="ends" { "Ends (optional, for more than a day)" }
        input id="ends" name="ends" type="date" value=(draft.ends)
            autofocus[ends_focus] aria-invalid=[ends_invalid] aria-describedby=[ends_described];
        fieldset {
            legend { "Repeats" }
            label for="repeat_unit" { "How often" }
            select id="repeat_unit" name="repeat_unit"
                autofocus[unit_focus] aria-invalid=[unit_invalid] aria-describedby=[unit_described] {
                option value="" selected[unit.is_empty()] { "Doesn't repeat" }
                @for each in Unit::ALL {
                    option value=(each.column()) selected[unit == each.column()] {
                        "Every " (each.column())
                    }
                }
            }
            label for="repeat_every" { "Every how many (2 for every other)" }
            // No min/max: "Doesn't repeat" ignores it, and the browser
            // shouldn't stop that saving; the server checks it when it counts.
            input id="repeat_every" name="repeat_every" type="number" inputmode="numeric"
                value=(draft.repeat_every)
                autofocus[every_focus] aria-invalid=[every_invalid] aria-describedby=[every_described];
        }
        label for="place" { "Where (optional)" }
        select id="place" name="place"
            autofocus[place_focus] aria-invalid=[place_invalid] aria-describedby=[place_described] {
            option value="" selected[draft.place.trim().is_empty()] { "Nowhere in particular" }
            @for place in places {
                option value=(place.id) selected[draft.place.trim() == place.id.to_string()] {
                    (place.name)
                }
            }
        }
    }
}

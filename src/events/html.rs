// Events' markup: the list's rows, an event's details, and the fields.
use maud::{Markup, html};
use sherwood::form::Marks;
use time::Date;

use super::model::{Draft, Event};
use crate::money::Direction;
use crate::places::Place;
use crate::todos::Refusal;
use crate::todos::repeat::{From, Repeat, Unit};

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
        small data-when { time datetime=(start) { (event.when(start, today)) } }
        // An event's occurrences come round regardless: no "missed".
        @if let Some(rule) = event.repeat() {
            " " small data-repeat { "↻ " (Repeat { from: From::Due, ..rule }.label()) }
        }
        @if let (Some(id), Some(place)) = (event.place_id, &event.place) {
            " " small data-place { "at " a href=(format!("/places/{id}")) { (place) } }
        }
        @if let Some(money) = event.money() {
            " " small data-amount { (money) }
        }
    }
}

// The event's fields: a refusal's message (the amount's in its fieldset),
// then title, dates, how it repeats, where and its amount in `currency`
// (income by default), the refused one marked and focused.
pub(super) fn fields(
    draft: &Draft,
    problem: Option<Refusal>,
    places: &[Place],
    currency: &str,
) -> Markup {
    let title_marks = Marks::of(problem, "title");
    let starts_marks = Marks::of(problem, "starts");
    let ends_marks = Marks::of(problem, "ends");
    let unit_marks = Marks::of(problem, "repeat_unit");
    let every_marks = Marks::of(problem, "repeat_every");
    let on_marks = Marks::of(problem, "repeat_on");
    let place_marks = Marks::of(problem, "place");
    let unit = draft.repeat_unit.trim();
    html! {
        @if let Some(problem) = problem.filter(|p| p.field != "amount") {
            (problem.error())
        }
        label for="title" { "Title" }
        input id="title" name="title" value=(draft.title) required autocomplete="off"
            placeholder="Mum's birthday"
            autofocus[title_marks.focus] aria-invalid=[title_marks.invalid] aria-describedby=[title_marks.described];
        label for="starts" { "Starts" }
        input id="starts" name="starts" type="date" value=(draft.starts) required
            autofocus[starts_marks.focus] aria-invalid=[starts_marks.invalid] aria-describedby=[starts_marks.described];
        label for="ends" { "Ends (optional, for more than a day)" }
        input id="ends" name="ends" type="date" value=(draft.ends)
            autofocus[ends_marks.focus] aria-invalid=[ends_marks.invalid] aria-describedby=[ends_marks.described];
        fieldset {
            legend { "Repeats" }
            label for="repeat_unit" { "How often" }
            select id="repeat_unit" name="repeat_unit"
                autofocus[unit_marks.focus] aria-invalid=[unit_marks.invalid] aria-describedby=[unit_marks.described] {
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
            input id="repeat_every" name="repeat_every" type="number"
                value=(draft.repeat_every)
                autofocus[every_marks.focus] aria-invalid=[every_marks.invalid] aria-describedby=[every_marks.described];
            div {
                input type="checkbox" id="repeat_on" name="repeat_on" value="last"
                    checked[draft.repeat_on.trim() == "last"] autofocus[on_marks.focus]
                    aria-invalid=[on_marks.invalid] aria-describedby=[on_marks.described];
                label for="repeat_on" { "On the month's last day (so 30 April, then 31 May)" }
            }
        }
        label for="place" { "Where (optional)" }
        select id="place" name="place"
            autofocus[place_marks.focus] aria-invalid=[place_marks.invalid] aria-describedby=[place_marks.described] {
            option value="" selected[draft.place.trim().is_empty()] { "Nowhere in particular" }
            @for place in places {
                option value=(place.id) selected[draft.place.trim() == place.id.to_string()] {
                    (place.name)
                }
            }
        }
        // An event's amount is income by default (a salary).
        (crate::money::fields(currency, &draft.amount, &draft.direction, Direction::Income, problem))
    }
}

// Editing a todo: its title, due date and place, on a page of its own
// (/todos/{id}/edit), reached from the pencil on its row. A plain form that
// saves and returns to the list (boosted with htmx, reloaded without). A
// todo's page also lists its sub-tasks and adds them; a sub-task's says
// whose it is, and that an empty date or place means its parent's.
use crate::accounts::Owner;
use crate::db::Pool;
use crate::db::Refused;
use crate::pages::Section;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::form::Marks;
use sherwood::{SiteContent, page};
use time::Date;

use crate::money::Direction;
use crate::places::kinds::{self, Kind};
use crate::places::{self, Place};
use crate::todos::repeat::{self, Repeat};
use crate::todos::{self, Draft, Refusal, Todo, Where};

// `?adding=1`: back from adding a sub-task, so the cursor goes to the next.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Adding {
    adding: String,
}

// GET /todos/{id}/edit[?adding=1]
pub async fn form(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
    Query(query): Query<Adding>,
) -> Response {
    let adding = if query.adding.is_empty() {
        SubForm::Idle
    } else {
        SubForm::Focused
    };
    match read(&pool, owner, id).await {
        Ok(Some(loaded)) => {
            let draft = saved_draft(&loaded.todo);
            edit_page(&content, &loaded, adding, &draft, None, StatusCode::OK)
        }
        Ok(None) => gone(&content),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// A refused sub-task add from this page: the page again, with the message
// at the sub-task field (its other fields as saved).
pub async fn refused_subtask(
    pool: &Pool,
    owner: Owner,
    content: &SiteContent,
    id: i64,
    title: &str,
    message: &'static str,
) -> Response {
    match read(pool, owner, id).await {
        Ok(Some(loaded)) => {
            let draft = saved_draft(&loaded.todo);
            let adding = SubForm::Refused { title, message };
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            edit_page(content, &loaded, adding, &draft, None, status)
        }
        Ok(None) => gone(content),
        Err(err) => SECTION.unavailable(content, &err),
    }
}

// The form as the todo is saved.
fn saved_draft(todo: &Todo) -> Draft {
    let repeat = todo.repeat();
    Draft {
        title: todo.title.clone(),
        due: todo.due.map(|due| due.to_string()).unwrap_or_default(),
        starts: todo
            .starts
            .map(|starts| starts.to_string())
            .unwrap_or_default(),
        places: todo.place_ids.clone(),
        kinds: todo.kind_ids.clone(),
        repeat_from: repeat
            .map(|r| r.from.column().to_owned())
            .unwrap_or_default(),
        repeat_every: repeat.map_or_else(|| "1".to_owned(), |r| r.every.to_string()),
        repeat_unit: repeat.map_or("week", |r| r.unit.column()).to_owned(),
        repeat_on: repeat
            .and_then(Repeat::on_column)
            .unwrap_or_default()
            .to_owned(),
        event: todo.event_id.map(|id| id.to_string()).unwrap_or_default(),
        amount: todo
            .amount
            .map(|amount| crate::money::field(amount, &todo.currency))
            .unwrap_or_default(),
        direction: todo
            .amount
            .map_or(Direction::Cost, Direction::of)
            .key()
            .to_owned(),
    }
}

// The event picker's value: an event's id, or empty for none (a sub-task's
// parent's); one that isn't in the list is refused.
fn pick_event(value: &str, loaded: &Loaded) -> Result<Option<i64>, Refusal> {
    match value.trim() {
        "" => Ok(None),
        value => value
            .parse::<i64>()
            .ok()
            .filter(|id| loaded.events.iter().any(|(event, _)| event == id))
            .map(Some)
            .ok_or(Refusal {
                field: "event",
                message: "Pick an event from the list.",
            }),
    }
}

// The ticked places and kinds (none: nowhere, or a sub-task's parent's);
// one that isn't in the lists is refused.
fn pick(draft: &Draft, loaded: &Loaded) -> Result<Where, Refusal> {
    let known = draft
        .places
        .iter()
        .all(|id| loaded.places.iter().any(|p| p.id == *id))
        && draft
            .kinds
            .iter()
            .all(|id| loaded.kinds.iter().any(|k| k.id == *id));
    if !known {
        return Err(Refusal {
            field: "place",
            message: "Pick places from the list.",
        });
    }
    Ok(Where {
        places: draft.places.clone(),
        kinds: draft.kinds.clone(),
    })
}

// The repeat rule as drafted: none, or a whole rule; "every" counts from a
// date, so needs one. A sub-task has none (it comes again with its todo).
fn repeat_rule(
    draft: &Draft,
    due: Option<time::Date>,
    todo: &Todo,
) -> Result<Option<Repeat>, Refusal> {
    let from = draft.repeat_from.trim();
    if from.is_empty() || todo.parent_id.is_some() {
        return Ok(None);
    }
    let from = repeat::From::parse(from).ok_or(Refusal {
        field: "repeat_from",
        message: "Pick how it repeats from the list.",
    })?;
    let every = draft
        .repeat_every
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|every| (1..=repeat::MAX_EVERY).contains(every))
        .ok_or(Refusal {
            field: "repeat_every",
            message: "Repeat every 1 to 999.",
        })?;
    let unit = repeat::Unit::parse(draft.repeat_unit.trim()).ok_or(Refusal {
        field: "repeat_unit",
        message: "Pick days, weeks, months or years.",
    })?;
    if from != repeat::From::Done && due.is_none() {
        return Err(Refusal {
            field: "due",
            message: "Give it a date to repeat from.",
        });
    }
    // The month's last day: for months and years counted from a date,
    // and that date a month's last, so the series starts where it carries
    // on (30 April, then 31 May).
    let last = draft.repeat_on.trim() == "last";
    if last {
        let refuse = |message| Refusal {
            field: "repeat_on",
            message,
        };
        if from == repeat::From::Done || !unit.counts_months() {
            return Err(refuse(
                "Only months and years, from its date, keep to a month's last day.",
            ));
        }
        if due.is_some_and(|due| due.day() != due.month().length(due.year())) {
            return Err(refuse("Give it a month's last day as its date first."));
        }
    }
    Ok(Some(Repeat {
        every,
        unit,
        from,
        last,
    }))
}

// POST /todos/{id}/edit: save, then back to the list (post/redirect/get).
// The page's own URL, so after a refusal (shown at the URL posted to) a
// reload or Back gets the page, not a 405.
pub async fn save(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Response {
    let draft = Draft::from_pairs(pairs);
    let loaded = match read(&pool, owner, id).await {
        Ok(Some(loaded)) => loaded,
        Ok(None) => return gone(&content),
        Err(err) => return SECTION.unavailable(&content, &err),
    };
    let at = pick(&draft, &loaded);
    let event = pick_event(&draft.event, &loaded);
    let checked = todos::check(&draft).and_then(|(title, due)| {
        let starts = starts(&draft, due)?;
        let repeat = repeat_rule(&draft, due, &loaded.todo)?;
        let amount = crate::money::check(
            &draft.amount,
            &draft.direction,
            Direction::Cost,
            &loaded.todo.currency,
        )?;
        Ok((title, due, at?, repeat, event?, amount, starts))
    });
    let (title, due, at, repeat, event, amount, starts) = match checked {
        Ok(checked) => checked,
        Err(refusal) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            return edit_page(
                &content,
                &loaded,
                SubForm::Idle,
                &draft,
                Some(refusal),
                status,
            );
        }
    };
    match todos::update(
        &pool, owner, id, &title, due, at, repeat, event, amount, starts,
    )
    .await
    {
        Ok(true) => Redirect::to(&back_to(&loaded.todo)).into_response(),
        Ok(false) => gone(&content),
        // The place, kind or event was deleted after the check above: the
        // foreign key refuses it, so say so as for any not in the lists (now
        // read again: the event's gone from it, or else a place or kind).
        Err(err) if err.is_foreign_key_violation() => match read(&pool, owner, id).await {
            Ok(Some(loaded)) => {
                let refusal = pick_event(&draft.event, &loaded).err().unwrap_or(Refusal {
                    field: "place",
                    message: "Pick places from the list.",
                });
                let status = StatusCode::UNPROCESSABLE_ENTITY;
                edit_page(
                    &content,
                    &loaded,
                    SubForm::Idle,
                    &draft,
                    Some(refusal),
                    status,
                )
            }
            Ok(None) => gone(&content),
            Err(err) => SECTION.unavailable(&content, &err),
        },
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// Where saving or cancelling goes: the list, a sub-task's parent open; a
// deeper one's parent's edit page, where it's listed (the list drills down).
fn back_to(todo: &Todo) -> String {
    match todo.parent_id {
        None => "/todos".to_owned(),
        Some(parent) if todo.depth > 1 => format!("/todos/{parent}/edit"),
        Some(parent) => format!("/todos?open={parent}"),
    }
}

// What the page shows: the todo, its sub-tasks, the places, kinds and
// events to pick from, and the titles to suggest (`todos::suggestions`).
struct Loaded {
    todo: Todo,
    subs: Vec<Todo>,
    places: Vec<Place>,
    kinds: Vec<Kind>,
    events: Vec<(i64, String)>,
    titles: Vec<String>,
    // A repeating todo's series' done copies: when each was done.
    history: Vec<Option<Date>>,
}

// None if it's gone.
async fn read(pool: &Pool, owner: Owner, id: i64) -> Result<Option<Loaded>, crate::db::Error> {
    let Some(todo) = todos::find(pool, owner, id).await? else {
        return Ok(None);
    };
    Ok(Some(Loaded {
        subs: todos::subtasks(pool, owner, id).await?,
        places: places::all(pool, owner).await?,
        kinds: kinds::all(pool, owner).await?,
        events: crate::events::choices(pool, owner).await?,
        titles: todos::suggestions(pool, owner).await?,
        history: match todo.series_id {
            Some(series) => todos::history(pool, owner, series).await?,
            None => Vec::new(),
        },
        todo,
    }))
}

// The sub-task form: as is, focused (after adding one), or refused.
#[derive(Clone, Copy)]
enum SubForm<'a> {
    Idle,
    Focused,
    Refused {
        title: &'a str,
        message: &'static str,
    },
}

fn edit_page(
    content: &SiteContent,
    loaded: &Loaded,
    adding: SubForm<'_>,
    draft: &Draft,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let Loaded {
        todo,
        subs,
        places,
        kinds,
        events,
        titles,
        history,
    } = loaded;
    let (sub_title, sub_problem) = match adding {
        SubForm::Refused { title, message } => (title, Some(message)),
        _ => ("", None),
    };
    let sub_marks = Marks::when(sub_problem.is_some(), "subtask");
    let id = todo.id;
    let back = back_to(todo);
    let parent = todo.parent_id.zip(todo.parent.as_deref());
    let body = html! {
        h1 { "Edit todo" }
        (todos::suggestions_list(titles, false))
        @if let Some((parent_id, parent)) = parent {
            p {
                "A sub-task of "
                a href=(format!("/todos/{parent_id}/edit")) { (parent) }
                ". Leave its date or event empty, or tick no place, for the parent's."
            }
        }
        form method="post" action=(format!("/todos/{id}/edit")) {
            // The cursor in the title, unless it's adding sub-tasks.
            (todos::fields("Todo", draft, problem, matches!(adding, SubForm::Idle)))
            @let starts_marks = Marks::of(problem, "starts");
            label for="starts" { "Starts (optional: not to do before this day)" }
            input id="starts" name="starts" type="date" value=(draft.starts)
                autofocus[starts_marks.focus]
                aria-invalid=[starts_marks.invalid] aria-describedby=[starts_marks.described];
            (where_picker(todo, places, kinds, draft, problem))
            p { a href="/places" { "Add or change places" } }
            (event_picker(todo, events, draft, problem))
            // What it costs or brings in; a todo's amount is a cost by default.
            (crate::money::fields(&todo.currency, &draft.amount, &draft.direction, Direction::Cost, problem))
            // A todo repeats (its sub-tasks come again with it).
            @if parent.is_none() { (repeat_fields(draft, problem, history)) }
            button { "Save" }
            " "
            a href=(back) { "Cancel" }
        }
        // Its sub-tasks, to `MAX_DEPTH` levels; at the deepest, a note.
        @if !todo.takes_subtasks() {
            p { "Sub-tasks go " (todos::MAX_DEPTH) " levels deep, so this one can't have its own." }
        } @else {
            section aria-labelledby="subtasks-heading" {
                h2 id="subtasks-heading" { "Sub-tasks" }
                @if !subs.is_empty() {
                    ul {
                        @for sub in subs {
                            li {
                                a href=(format!("/todos/{}/edit", sub.id)) {
                                    @if sub.done { s { (sub.title) } } @else { (sub.title) }
                                }
                                @if sub.done { " (done)" }
                            }
                        }
                    }
                }
                form method="post" action=(format!("/todos/{id}/subtasks")) {
                    input type="hidden" name="back" value="edit";
                    @if let Some(message) = sub_problem {
                        (sherwood::form::error("subtask", message))
                    }
                    label for="subtask" { "New sub-task" }
                    input id="subtask" name="title" value=(sub_title) required list="suggestions"
                        maxlength="200"
                        autocomplete="off"
                        autofocus[!matches!(adding, SubForm::Idle)]
                        aria-invalid=[sub_marks.invalid] aria-describedby=[sub_marks.described];
                    button { "Add" }
                }
            }
        }
    };
    // "Edit: Milk", so tabs and history entries tell todos apart.
    let title = match draft.title.trim() {
        "" => "Edit todo".to_owned(),
        title => format!("Edit: {title}"),
    };
    (status, Html(page(&title, &body, content))).into_response()
}

// The "Where" picker: a box for each place and kind of place (any place
// of it), as many ticked as it can be done at; none is nowhere (for a
// sub-task, "Same as" its parent's).
fn where_picker(
    todo: &Todo,
    places: &[Place],
    kinds: &[Kind],
    draft: &Draft,
    problem: Option<Refusal>,
) -> Markup {
    let marks = Marks::of(problem, "place");
    // A sub-task's "same as": its parent's places and kinds, or nowhere.
    let same = todo.parent.as_deref().map(|parent| {
        let at = todos::where_label(&todo.parent_places, &todo.parent_kinds)
            .unwrap_or_else(|| "nowhere in particular".to_owned());
        format!("None ticked: same as {parent} ({at}).")
    });
    // The first box takes the cursor and the error's marks, when refused.
    let first = places
        .first()
        .map(|place| format!("at-place-{}", place.id))
        .or_else(|| kinds.first().map(|kind| format!("at-kind-{}", kind.id)));
    let is_first = |name: &str| first.as_deref() == Some(name);
    // The group is described by the refusal and the "same as" hint; the
    // first box, marked when refused, by the refusal too.
    let described: Vec<&str> = [
        marks.described.as_deref(),
        same.as_ref().map(|_| "place-same"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let described = (!described.is_empty()).then(|| described.join(" "));
    html! {
        // Places, and kinds of place (any place of each): as many as it
        // can be done at.
        fieldset id="place" aria-describedby=[described] {
            legend { "Where (optional)" }
            @if let Some(same) = &same { p { small id="place-same" { (same) } } }
            @for place in places {
                @let input = format!("at-place-{}", place.id);
                div {
                    input type="checkbox" id=(input) name="places" value=(place.id)
                        checked[draft.places.contains(&place.id)]
                        autofocus[marks.focus && is_first(&input)]
                        aria-invalid=[marks.invalid.filter(|_| is_first(&input))]
                        aria-describedby=[marks.described.as_ref().filter(|_| is_first(&input))];
                    label for=(input) { (place.name) }
                }
            }
            @for kind in kinds {
                @let input = format!("at-kind-{}", kind.id);
                div {
                    input type="checkbox" id=(input) name="kinds" value=(kind.id)
                        checked[draft.kinds.contains(&kind.id)]
                        autofocus[marks.focus && is_first(&input)]
                        aria-invalid=[marks.invalid.filter(|_| is_first(&input))]
                        aria-describedby=[marks.described.as_ref().filter(|_| is_first(&input))];
                    label for=(input) { "any " (kind.name) }
                }
            }
            @if places.is_empty() && kinds.is_empty() { p { "No places yet." } }
        }
    }
}

// The "For" picker: no event (for a sub-task, "Same as" its parent's), or
// one of the account's events.
fn event_picker(
    todo: &Todo,
    events: &[(i64, String)],
    draft: &Draft,
    problem: Option<Refusal>,
) -> Markup {
    let marks = Marks::of(problem, "event");
    let chosen = draft.event.trim();
    html! {
        label for="event" { "For an event (optional)" }
        select id="event" name="event"
            autofocus[marks.focus]
            aria-invalid=[marks.invalid] aria-describedby=[marks.described] {
            option value="" {
                @match &todo.parent {
                    Some(parent) => {
                        "Same as " (parent) " ("
                        (todo.parent_event.as_deref().unwrap_or("no event")) ")"
                    },
                    None => "No event",
                }
            }
            @for (id, title) in events {
                option value=(id) selected[chosen == id.to_string()] { (title) }
            }
        }
        p { a href="/events" { "Add or change events" } }
    }
}

// Its start as drafted: none, or a real date no later than its due date
// (a start alone is fine).
fn starts(draft: &Draft, due: Option<time::Date>) -> Result<Option<time::Date>, Refusal> {
    let refuse = |message| Refusal {
        field: "starts",
        message,
    };
    match draft.starts.trim() {
        "" => Ok(None),
        text => match crate::dates::parse(text) {
            Some(starts) if due.is_none_or(|due| starts <= due) => Ok(Some(starts)),
            Some(_) => Err(refuse("Start it on or before its due date.")),
            None => Err(refuse("Give a real date, or none.")),
        },
    }
}

// The repeat rule's fields: how it repeats (not, every N units from its
// date, each owed or missed ones skipped, or N units after it's done),
// then N and the unit; and when its series was done before.
fn repeat_fields(draft: &Draft, problem: Option<Refusal>, history: &[Option<Date>]) -> Markup {
    let from_marks = Marks::of(problem, "repeat_from");
    let every_marks = Marks::of(problem, "repeat_every");
    let unit_marks = Marks::of(problem, "repeat_unit");
    let on_marks = Marks::of(problem, "repeat_on");
    let from = draft.repeat_from.trim();
    let unit = draft.repeat_unit.trim();
    let message = problem.filter(|p| p.field.starts_with("repeat_"));
    // "22 Dec, 15 Dec" (empty for one neither done on a day nor due).
    let today = crate::dates::today();
    let done_before = history
        .iter()
        .map(|date| {
            date.map(|d| crate::dates::label(d, today))
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(", ");
    html! {
        fieldset {
            legend { "Repeat" }
            @if let Some(problem) = message {
                (problem.error())
            }
            label for="repeat_from" { "Repeats" }
            select id="repeat_from" name="repeat_from" autofocus[from_marks.focus]
                aria-invalid=[from_marks.invalid] aria-describedby=[from_marks.described] {
                option value="" selected[from.is_empty()] { "Doesn't repeat" }
                option value="due" selected[from == "due"] { "Every…, from its date, each one owed" }
                option value="skip" selected[from == "skip"] {
                    "Every…, from its date, skipping missed ones"
                }
                option value="done" selected[from == "done"] { "…after it's done" }
            }
            label for="repeat_every" { "How many" }
            input id="repeat_every" name="repeat_every" type="number" min="1"
                max=(repeat::MAX_EVERY) value=(draft.repeat_every) autofocus[every_marks.focus]
                aria-invalid=[every_marks.invalid] aria-describedby=[every_marks.described];
            label for="repeat_unit" { "Of" }
            select id="repeat_unit" name="repeat_unit" autofocus[unit_marks.focus]
                aria-invalid=[unit_marks.invalid] aria-describedby=[unit_marks.described] {
                @for option in repeat::Unit::ALL {
                    @let value = option.column();
                    option value=(value) selected[unit == value] { (value) "s" }
                }
            }
            // Months and years only, from a month's last day (checked on
            // save): a rule on the 30th of April means the 30th, or the
            // last day; this says which.
            div {
                input type="checkbox" id="repeat_on" name="repeat_on" value="last"
                    checked[draft.repeat_on.trim() == "last"] autofocus[on_marks.focus]
                    aria-invalid=[on_marks.invalid] aria-describedby=[on_marks.described];
                label for="repeat_on" { "On the month's last day (so 30 April, then 31 May)" }
            }
            @if !history.is_empty() {
                p data-history {
                    "Done before: " (done_before)
                }
            }
        }
    }
}

const SECTION: Section = Section {
    heading: "Edit todo",
    back: ("/todos", "Back to the list"),
    log: "editing a todo",
};

// A todo deleted meanwhile (elsewhere, or over SSH).
fn gone(content: &SiteContent) -> Response {
    SECTION.message(content, StatusCode::NOT_FOUND, "That todo's gone.")
}

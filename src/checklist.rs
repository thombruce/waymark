// A checklist of todos (a place's "Everything here"): each
// row a checkbox, the title, why it's here (a kind) and when, an edit link;
// a todo's sub-tasks under it when they're here too (else on their own,
// labelled with it); open first, done ones sinking. Ticks go to the page's
// tick route (`Here::tick`): without JS each row's form posts it; with htmx the
// section does, one at a time in order (`queue all`), each answer swapping
// its contents, so the last answer to land is the newest, however slow
// the connection.
use std::collections::HashSet;

use crate::accounts::Owner;
use crate::db::Pool;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{Htmx, Retarget, SiteContent, page};
use time::Date;

use crate::todos::{self, Todo};

// The place a checklist is for: its id (ticks post to its `tick`) and its
// kinds' names (why a todo is here, when by a kind).
pub struct Here<'a> {
    pub place: i64,
    pub kinds: &'a [String],
}

impl Here<'_> {
    fn tick(&self) -> String {
        format!("/places/{}/tick", self.place)
    }

    // Why it's here, when not at the place itself: the kinds of place it's
    // at that this place is ("any pharmacy or any supermarket").
    fn via(&self, todo: &Todo) -> Option<String> {
        if todo.effective_place_ids.contains(&self.place) {
            return None;
        }
        let kinds: Vec<String> = (todo.effective_kinds.iter())
            .filter(|kind| self.kinds.contains(kind))
            .cloned()
            .collect();
        todos::where_label(&[], &kinds)
    }
}

// The status line and the checklist, posting ticks to the place's.
pub fn section(content: &SiteContent, here: &Here, todos: &[Todo]) -> Markup {
    let tick = here.tick();
    html! {
        // Where a failed tick's message goes, outside the checklist.
        div id="here-status" role="alert" {}
        section id="here"
            hx-post=(tick) hx-trigger="change" hx-target="this"
            hx-swap="innerHTML" hx-sync="this:queue all"
            // An object literal: htmx wraps anything else in braces.
            // `open`: "Not yet" open as the tick is sent, to keep it so.
            hx-vals="js:{todo: event.target.dataset.todo, done: event.target.checked ? 'on' : '', open: document.getElementById('here-not-yet')?.open ? 'on' : ''}" {
            (contents(content, here, todos, None, false))
        }
    }
}

// A checklist's contents, what's in `section#here` (what a tick swaps): each todo with, under it, its
// sub-tasks that are here too, and theirs, at every level (a sub-task here
// whose parent isn't stands on its own, labelled with it). Open ones first,
// done ones sinking, at each level.
pub fn contents(
    content: &SiteContent,
    here: &Here,
    todos: &[Todo],
    ticked: Option<i64>,
    was_open: bool,
) -> Markup {
    let today = crate::dates::today();
    let shown: HashSet<i64> = todos.iter().map(|t| t.id).collect();
    let subs = todos::tree(todos);
    // Those not yet started wait apart, at the end, as on the list.
    let (later, top): (Vec<&Todo>, Vec<&Todo>) = todos
        .iter()
        .filter(|t| t.parent_id.is_none_or(|parent| !shown.contains(&parent)))
        .partition(|t| t.not_yet(today));
    let top = sinking(top);
    // Open as it was, or when the tick was in it (one unticked moves into
    // it), so its checkbox can take the cursor back.
    let by_id: std::collections::HashMap<i64, &Todo> = todos.iter().map(|t| (t.id, t)).collect();
    let mut row_of = ticked.and_then(|id| by_id.get(&id).copied());
    while let Some(parent) = row_of
        .and_then(|t| t.parent_id)
        .and_then(|parent| by_id.get(&parent).copied())
    {
        row_of = Some(parent);
    }
    let open = was_open || row_of.is_some_and(|t| later.iter().any(|l| l.id == t.id));
    html! {
        @if top.is_empty() {
            p { @if later.is_empty() { "Nothing to do here." } @else { "Nothing to do here now." } }
        } @else {
            ul {
                @for todo in top {
                    (row(content, here, todo, &subs, false, today))
                }
            }
        }
        @if !later.is_empty() {
            details id="here-not-yet" open[open] {
                summary { "Not yet (" (later.len()) ")" }
                ul {
                    @for todo in later {
                        (row(content, here, todo, &subs, false, today))
                    }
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
// link; its sub-tasks here (in `tree`) under it, and theirs.
fn row(
    content: &SiteContent,
    here: &Here,
    todo: &Todo,
    tree: &todos::Tree<'_>,
    nested: bool,
    today: Date,
) -> Markup {
    let subs = sinking(tree.get(&todo.id).cloned().unwrap_or_default());
    let checkbox = format!("here-done-{}", todo.id);
    // Why it's here (its kinds) and its date describe the checkbox, as on
    // the list.
    let via_id = format!("here-via-{}", todo.id);
    let via = here.via(todo);
    let tick = here.tick();
    // Its start (its own or its todo's), while that's to come.
    let starts = todo.effective_starts.filter(|s| !todo.done && *s > today);
    let described: Vec<String> = [
        via.as_ref().map(|_| via_id.clone()),
        starts.map(|_| format!("starts-{}", todo.id)),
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
            form method="post" action=(tick) {
                // The checkbox first: Drizzle's checklist shape.
                input type="checkbox" id=(checkbox) name="done" checked[todo.done]
                    data-todo=(todo.id) autocomplete="off"
                    aria-describedby=[described];
                input type="hidden" name="todo" value=(todo.id);
                noscript { button aria-label=(format!("Save: {title}")) { "Save" } }
            }
            label for=(checkbox) {
                @if todo.done { s { (title) } } @else { (title) }
            }
            @if let Some(kinds) = &via {
                " " small id=(via_id) data-via { (kinds) }
            }
            @if let Some(starts) = starts {
                " " (todos::starts_date(todo.id, starts, todo.effective_due.is_some(), today))
            }
            @if let Some(due) = &todo.effective_due {
                " " (todos::due_date(todo.id, *due, todo.done, today))
            }
            @if let Some(money) = todo.money() {
                " " small data-amount { (money) }
            }
            a href=(format!("/todos/{}/edit", todo.id)) aria-label=(format!("Edit: {title}")) {
                (todos::icon(content, "pencil"))
            }
            @if !subs.is_empty() {
                ul {
                    @for sub in subs { (row(content, here, sub, tree, true, today)) }
                }
            }
        }
    }
}

// A tick as posted: the todo, and `done` when ticked (absent from the form,
// empty from htmx, when not).
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Tick {
    todo: String,
    done: Option<String>,
    // "on" when "Not yet" was open.
    open: Option<String>,
}

impl Tick {
    // The todo ticked, if it's a todo's id.
    pub fn todo(&self) -> Option<i64> {
        self.todo.trim().parse().ok()
    }

    // Whether "Not yet" was open.
    pub fn open(&self) -> bool {
        self.open.as_deref() == Some("on")
    }
}

// Tick (or untick) it; not a todo's id ticks nothing.
pub async fn apply(pool: &Pool, owner: Owner, tick: &Tick) -> Result<(), crate::db::Error> {
    if let Some(todo) = tick.todo() {
        let done = tick.done.as_ref().is_some_and(|d| !d.is_empty());
        todos::set_done(pool, owner, todo, done).await?;
    }
    Ok(())
}

// A failed tick: for htmx, the message in the status line, the checklist
// kept; else a page saying so.
pub fn failed(hx: &Htmx, content: &SiteContent, err: &crate::db::Error) -> Response {
    tracing::error!("ticking a checklist: {err}");
    if hx.fragment() {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Retarget::new("#here-status", "innerHTML"),
            Html(todos::UNAVAILABLE),
        )
            .into_response()
    } else {
        let body = html! { h1 { "Waymark" } p role="alert" { (todos::UNAVAILABLE) } };
        let page = page("Waymark", &body, content);
        (StatusCode::INTERNAL_SERVER_ERROR, Html(page)).into_response()
    }
}

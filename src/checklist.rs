// A checklist of todos (a place's "Everything here", a tag's page): each
// row a checkbox, the title, why it's here (a kind) and when, an edit link;
// a todo's sub-tasks under it when they're here too (else on their own,
// labelled with it); open first, done ones sinking. Ticks go to the page's
// tick route (`tick`): without JS each row's form posts it; with htmx the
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

// The status line and the checklist, posting ticks to `tick`.
pub fn section(content: &SiteContent, tick: &str, todos: &[Todo]) -> Markup {
    html! {
        // Where a failed tick's message goes, outside the checklist.
        div id="here-status" role="alert" {}
        section id="here"
            hx-post=(tick) hx-trigger="change" hx-target="this"
            hx-swap="innerHTML" hx-sync="this:queue all"
            // An object literal: htmx wraps anything else in braces.
            hx-vals="js:{todo: event.target.dataset.todo, done: event.target.checked ? 'on' : ''}" {
            (contents(content, tick, todos, None))
        }
    }
}

// A checklist's contents, what's in `section#here` (what a tick swaps): each todo with, under it, its
// sub-tasks that are here too, and theirs, at every level (a sub-task here
// whose parent isn't stands on its own, labelled with it). Open ones first,
// done ones sinking, at each level.
// `focus`: the todo whose checkbox takes the cursor (where a tick took one
// away, in a view hiding done ones).
pub fn contents(content: &SiteContent, tick: &str, todos: &[Todo], focus: Option<i64>) -> Markup {
    let today = crate::dates::today();
    let here: HashSet<i64> = todos.iter().map(|t| t.id).collect();
    let subs = todos::tree(todos);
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
                    (row(content, tick, todo, &subs, false, focus, today))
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
    tick: &str,
    todo: &Todo,
    tree: &todos::Tree<'_>,
    nested: bool,
    focus: Option<i64>,
    today: Date,
) -> Markup {
    let subs = sinking(tree.get(&todo.id).cloned().unwrap_or_default());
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
            form method="post" action=(tick) {
                // The checkbox first: Drizzle's checklist shape.
                input type="checkbox" id=(checkbox) name="done" checked[todo.done]
                    data-todo=(todo.id) autocomplete="off" autofocus[focus == Some(todo.id)]
                    aria-describedby=[described];
                input type="hidden" name="todo" value=(todo.id);
                noscript { button aria-label=(format!("Save: {title}")) { "Save" } }
            }
            label for=(checkbox) {
                @if todo.done { s { (title) } } @else { (title) }
            }
            @if let Some(kind) = todo.effective_kind() {
                " " small id=(via) data-via { "any " (kind) }
            }
            @if let Some(due) = &todo.effective_due {
                " " (todos::due_date(todo.id, *due, todo.done, today))
            }
            a href=(format!("/todos/{}/edit", todo.id)) aria-label=(format!("Edit: {title}")) {
                (todos::icon(content, "pencil"))
            }
            @if !subs.is_empty() {
                ul {
                    @for sub in subs { (row(content, tick, sub, tree, true, focus, today)) }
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
}

impl Tick {
    // The todo ticked, if it's a todo's id.
    pub fn todo(&self) -> Option<i64> {
        self.todo.trim().parse().ok()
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

// The checklist's page gone (a view deleted elsewhere): for htmx, said in
// the status line with a way back, the checklist kept; else a page saying
// so.
pub fn gone(hx: &Htmx, content: &SiteContent, text: &str, back: (&str, &str)) -> Response {
    let (href, label) = back;
    let note = html! { (text) " " a href=(href) { (label) } };
    if hx.fragment() {
        (
            StatusCode::NOT_FOUND,
            Retarget::new("#here-status", "innerHTML"),
            Html(note.into_string()),
        )
            .into_response()
    } else {
        let body = html! { h1 { "Waymark" } p role="alert" { (note) } };
        (StatusCode::NOT_FOUND, Html(page("Waymark", &body, content))).into_response()
    }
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

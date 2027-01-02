// The list's markup: the add form and list (`list`), each todo's row
// (`item`) with its sub-tasks (`subtask_list`), the shared title fields,
// icons, and title suggestions.
use sherwood::form::Marks;
use std::collections::HashMap;

use maud::{Markup, html};
use sherwood::SiteContent;
use time::Date;

use super::model::{Draft, MAX_TITLE, Open, Refusal, Todo};
use crate::dates;

// The suggestions, for the title fields that name it (`list="suggestions"`);
// `oob` in a row's answer, which htmx then swaps in for the page's by id.
pub fn suggestions_list(titles: &[String], oob: bool) -> Markup {
    html! {
        datalist id="suggestions" hx-swap-oob=[oob.then_some("true")] {
            @for title in titles { option value=(title) {} }
        }
    }
}

// Where the cursor goes when the list is drawn: the add form (after an
// add, a delete, a refusal), a todo's checkbox (a repeating one's next,
// after ticking it), or nowhere (htmx keeps it on the control used; `Near`
// a todo's, so its section is drawn open to hold it: a move in "Not yet").
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    None,
    Form,
    Todo(i64),
    Near(i64),
}

impl Focus {
    // Whether the cursor goes to this todo's row.
    fn on(self, id: i64) -> bool {
        self == Self::Todo(id) || self == Self::Near(id)
    }
}

impl From<bool> for Focus {
    fn from(form: bool) -> Self {
        if form { Self::Form } else { Self::None }
    }
}

// The add form and the list: what an add or a move swaps.
pub(super) fn list(
    todos: &[Todo],
    titles: &[String],
    content: &SiteContent,
    draft: &Draft,
    problem: Option<Refusal>,
    focus: Focus,
    open: Option<(i64, Open<'_>)>,
) -> Markup {
    let today = dates::today();
    let subs = tree(todos);
    // Those not yet started wait apart, at the end ("Not yet").
    let (later, top): (Vec<&Todo>, Vec<&Todo>) = todos
        .iter()
        .filter(|t| t.parent_id.is_none())
        .partition(|t| t.not_yet(today));
    let open_for = |id: i64| {
        open.filter(|(open, _)| *open == id)
            .map_or(Open::No, |(_, open)| open)
    };
    html! {
        section id="todos" {
            // In the section, so each swap of it brings the latest.
            (suggestions_list(titles, false))
            form method="post" action="/todos"
                hx-post="/todos" hx-target="#todos" hx-swap="outerHTML" {
                (fields("New todo", draft, problem, focus == Focus::Form))
                button { "Add" }
            }
            @if top.is_empty() {
                p { @if later.is_empty() { "Nothing to do." } @else { "Nothing to do now." } }
            } @else {
                // Draggable with JS (assets/todos.js, which loads SortableJS
                // from this URL); the ↑/↓ buttons work without.
                ul data-sortable=(content.asset_href("vendor/sortable.esm.js")) {
                    @for todo in top {
                        @let focused = focus == Focus::Todo(todo.id);
                        (item(todo, &subs, open_for(todo.id), focused, content, today))
                    }
                }
            }
            // Not draggable (no `data-sortable`): their order waits with
            // them; ↑/↓ move among them.
            @if !later.is_empty() {
                // Open when the cursor goes to one of them (a repeating
                // todo's next copy, one just unticked, or the ↑/↓ just
                // used): a hidden control can't take it.
                details id="not-yet" open[later.iter().any(|t| focus.on(t.id))] {
                    summary { "Not yet (" (later.len()) ")" }
                    ul {
                        @for todo in later {
                            @let focused = focus == Focus::Todo(todo.id);
                            (item(todo, &subs, open_for(todo.id), focused, content, today))
                        }
                    }
                }
            }
        }
    }
}

// Each todo's sub-tasks, by its id, in list order.
pub type Tree<'a> = HashMap<i64, Vec<&'a Todo>>;

// The amounts of every open sub-task below `id`, at all levels, costs and
// income apart (a shop's costs and a refund each said, not netted): "sub-
// tasks £1.20 · +£5.00". None when none has one. Beside the todo's own
// amount, not added to it.
pub fn subtotal(tree: &Tree<'_>, id: i64, currency: &str) -> Option<String> {
    fn walk(tree: &Tree<'_>, id: i64, costs: &mut Option<i64>, income: &mut Option<i64>) {
        for sub in tree.get(&id).into_iter().flatten() {
            if let Some(amount) = sub.amount.filter(|_| !sub.done) {
                let total = if amount > 0 {
                    &mut *income
                } else {
                    &mut *costs
                };
                // ponytail: past i64 (~92,000 amounts at the 12-digit most),
                // the total stops growing rather than wrapping or saying
                // nothing; checked, with an "over" marker, if that's real.
                *total = Some(total.unwrap_or(0).saturating_add(amount));
            }
            walk(tree, sub.id, costs, income);
        }
    }
    let (mut costs, mut income) = (None, None);
    walk(tree, id, &mut costs, &mut income);
    let said: Vec<String> = [costs, income]
        .into_iter()
        .flatten()
        .map(|total| crate::money::format(total, currency))
        .collect();
    (!said.is_empty()).then(|| format!("sub-tasks {}", said.join(" · ")))
}

pub fn tree(todos: &[Todo]) -> Tree<'_> {
    let mut subs: Tree<'_> = HashMap::new();
    for todo in todos {
        if let Some(parent) = todo.parent_id {
            subs.entry(parent).or_default().push(todo);
        }
    }
    subs
}

// How many todos are below this one, at every level.
fn below(tree: &Tree<'_>, id: i64) -> usize {
    tree.get(&id).map_or(0, |subs| {
        subs.iter()
            .map(|sub| below(tree, sub.id).saturating_add(1))
            .fold(0, usize::saturating_add)
    })
}

// The title and due-date inputs, with a refusal's message, shared by the
// add form and the edit page. The field a refusal is about is marked
// invalid, described by it, and takes the focus; otherwise, when focusing,
// the title does.
pub fn fields(title_label: &str, draft: &Draft, problem: Option<Refusal>, focus: bool) -> Markup {
    let title_marks = Marks::of(problem, "title");
    let due_marks = Marks::of(problem, "due");
    html! {
        // The repeat fields' and the amount's messages are shown in their
        // fieldsets, beside them.
        @if let Some(problem) = problem.filter(|p| !p.field.starts_with("repeat_") && p.field != "amount") {
            (problem.error())
        }
        label for="title" { (title_label) }
        input id="title" name="title" value=(draft.title) required list="suggestions"
            autofocus[title_marks.focus || (focus && problem.is_none())]
            maxlength=(MAX_TITLE) autocomplete="off"
            aria-invalid=[title_marks.invalid] aria-describedby=[title_marks.described];
        label for="due" { "Due (optional)" }
        input id="due" name="due" type="date" value=(draft.due)
            autofocus[due_marks.focus]
            aria-invalid=[due_marks.invalid] aria-describedby=[due_marks.described];
    }
}

// One todo, a checklist row: what ticking it swaps. The checkbox is first,
// in its own form (Drizzle's checklist shape), and htmx posts it on change;
// without JS a Save button does. The title is its label, so it names the
// checkbox and ticking it ticks the box. Each other action is a button in
// its own form, so it works without JS; htmx swaps the list (moves,
// delete). Controls have ids so htmx keeps focus on the one used.
//
// A todo with sub-tasks ends in a <details>: "2 of 5 done" at the end of the
// row, then, below it, the sub-tasks (rows like this, dragged within it)
// and a form to add one. A sub-task's actions answer with its parent's item, so they
// target that. A sub-task with its own ends in their count instead, a link
// to its edit page, where they're listed (the list drills down).
// `focused`: the cursor on its checkbox when drawn (a repeating todo's next,
// just made by ticking the last).
pub(super) fn item(
    todo: &Todo,
    tree: &Tree<'_>,
    open: Open<'_>,
    focused: bool,
    content: &SiteContent,
    today: Date,
) -> Markup {
    if !todo.current {
        return history_item(todo);
    }
    let action = |verb: &str| format!("/todos/{}/{verb}", todo.id);
    let checkbox = format!("done-{}", todo.id);
    let is_sub = todo.parent_id.is_some();
    let subs = tree.get(&todo.id).map_or(&[][..], Vec::as_slice);
    // A sub-task's actions answer with its parent; a todo's moves and delete
    // with the list.
    let parent_target = todo.parent_id.map(|parent| format!("#todo-{parent}"));
    let list_target = parent_target.clone().unwrap_or_else(|| "#todos".to_owned());
    let done_target = parent_target.unwrap_or_else(|| "closest li".to_owned());
    // Deleting takes every level below, so the label counts them all.
    let delete_label = match below(tree, todo.id) {
        0 => format!("Delete: {}", todo.title),
        1 => format!("Delete: {} and its sub-task", todo.title),
        n => format!("Delete: {} and its {n} sub-tasks", todo.title),
    };
    html! {
        li id=(format!("todo-{}", todo.id)) data-id=(todo.id) {
            // hx-sync: a second tick while the first is in flight replaces it
            // (safe, as done is set, not toggled), rather than queueing on
            // a form the first answer swaps out, which htmx then drops.
            form method="post" action=(action("done"))
                hx-post=(action("done")) hx-trigger="change" hx-sync="this:replace"
                hx-target=(done_target) hx-swap="outerHTML" {
                // autocomplete=off: Firefox restores checkbox states on reload
                // by position, which puts ticks on the wrong rows if the list
                // changed elsewhere.
                input type="checkbox" id=(checkbox) name="done" checked[todo.done]
                    autocomplete="off" autofocus[focused]
                    aria-describedby=[described_by(todo, today)];
                noscript { button aria-label=(format!("Save: {}", todo.title)) { "Save" } }
            }
            // Done: struck through (`<s>`, no longer relevant), as the
            // server draws it after a tick.
            label for=(checkbox) {
                @if todo.done { s { (todo.title) } } @else { (todo.title) }
            }
            @if todo.in_progress() {
                small id=(format!("stage-{}", todo.id)) data-stage { "in progress" }
            }
            @if let Some(at) = todo.at() {
                small id=(format!("place-{}", todo.id)) data-place { (at) }
            }
            @if let Some((event, title)) = todo.own_event() {
                small id=(format!("event-{}", todo.id)) data-event {
                    "for " a href=(format!("/events/{event}")) { (title) }
                }
            }
            @if let Some(starts) = todo.starts_later(today) {
                (starts_date(todo.id, starts, todo.due.is_some(), today))
            }
            @if let Some(due) = &todo.due {
                (due_date(todo.id, *due, todo.done, today))
            }
            @if let Some(rule) = todo.repeat() {
                small id=(format!("repeat-{}", todo.id)) data-repeat { "↻ " (rule.label()) }
            }
            @if let Some(money) = todo.money() {
                small id=(format!("amount-{}", todo.id)) data-amount { (money) }
            }
            @if let Some(total) = subtotal(tree, todo.id, &todo.currency) {
                small data-subtotal { (total) }
            }
            a href=(format!("/todos/{}/edit", todo.id))
                aria-label=(format!("Edit: {}", todo.title)) {
                (icon(content, "pencil"))
            }
            // "list" or "sub": each list drags only its own rows' handles
            // (the list's would otherwise catch a sub-task's, and drag its
            // parent).
            span data-handle=(if is_sub { "sub" } else { "list" }) hidden aria-hidden="true"
                title="Drag to reorder" {
                (icon(content, "grip-vertical"))
            }
            form method="post" action=(action("up"))
                hx-post=(action("up")) hx-target=(list_target) hx-swap="outerHTML" {
                button id=(format!("up-{}", todo.id))
                    aria-label=(format!("Move up: {}", todo.title)) {
                    (icon(content, "chevron-up"))
                }
            }
            form method="post" action=(action("down"))
                hx-post=(action("down")) hx-target=(list_target) hx-swap="outerHTML" {
                button id=(format!("down-{}", todo.id))
                    aria-label=(format!("Move down: {}", todo.title)) {
                    (icon(content, "chevron-down"))
                }
            }
            form method="post" action=(action("delete"))
                hx-post=(action("delete")) hx-target=(list_target) hx-swap="outerHTML" {
                button id=(format!("delete-{}", todo.id)) aria-label=(delete_label) {
                    (icon(content, "trash-2"))
                }
            }
            // Last, so keyboard and reading order are the row's own first,
            // then its sub-tasks: the summary ends the row, the contents
            // drop below it (waymark.css).
            @if is_sub {
                @if !subs.is_empty() {
                    (subtask_count(todo, subs))
                }
            } @else if !subs.is_empty() || !matches!(open, Open::No) {
                (subtask_list(todo, tree, open, content, today))
            }
        }
    }
}

// A repeating todo's copy ticked today (history): its tick shown, struck
// through, and nothing to do with it (history is left alone). No
// `data-id`, so a drag's posted order leaves it out, and no handle.
fn history_item(todo: &Todo) -> Markup {
    let checkbox = format!("done-{}", todo.id);
    // Described, so it isn't heard as a second checkbox of the same name.
    let note = format!("done-today-{}", todo.id);
    html! {
        li id=(format!("todo-{}", todo.id)) data-history {
            input type="checkbox" id=(checkbox) checked disabled aria-describedby=(note);
            label for=(checkbox) { s { (todo.title) } }
            small id=(note) data-repeat { "done today" }
        }
    }
}

// A sub-task's own sub-tasks, as a count ("1 of 3") linking to its edit
// page, which lists them: the list goes one level down from each todo.
fn subtask_count(todo: &Todo, subs: &[&Todo]) -> Markup {
    let done = subs.iter().filter(|sub| sub.done).count();
    html! {
        a href=(format!("/todos/{}/edit", todo.id)) data-subcount
            aria-label=(format!("Sub-tasks of {}: {done} of {} done", todo.title, subs.len())) {
            (done) " of " (subs.len()) " done"
        }
    }
}

// A todo's sub-tasks, under a "2 of 5 done" disclosure, with the form to
// add one (its first comes from the todo's edit page).
fn subtask_list(
    todo: &Todo,
    tree: &Tree<'_>,
    open: Open<'_>,
    content: &SiteContent,
    today: Date,
) -> Markup {
    let subs = tree.get(&todo.id).map_or(&[][..], Vec::as_slice);
    let done = subs.iter().filter(|sub| sub.done).count();
    let input = format!("subtask-{}", todo.id);
    let (draft, problem) = match open {
        Open::Refused { title, message } => (title, Some(message)),
        _ => ("", None),
    };
    let action = format!("/todos/{}/subtasks", todo.id);
    let marks = Marks::when(problem.is_some(), &input);
    html! {
        details id=(format!("subtasks-{}", todo.id)) open[!matches!(open, Open::No)] {
            @if subs.is_empty() {
                summary { "No sub-tasks" }
            } @else {
                summary aria-label=(format!("Sub-tasks: {done} of {} done", subs.len())) {
                    (done) " of " (subs.len()) " done"
                }
            }
            @if !subs.is_empty() {
                // Draggable within the todo only (assets/todos.js).
                ul data-sortable=(content.asset_href("vendor/sortable.esm.js")) data-parent=(todo.id) {
                    @for sub in subs { (item(sub, tree, Open::No, false, content, today)) }
                }
            }
            form method="post" action=(action)
                hx-post=(action) hx-target=(format!("#todo-{}", todo.id)) hx-swap="outerHTML" {
                @if let Some(problem) = problem {
                    (sherwood::form::error(&input, problem))
                }
                label for=(input) { "Add to " (todo.title) }
                input id=(input) name="title" value=(draft) required list="suggestions"
                    maxlength=(MAX_TITLE)
                    autocomplete="off"
                    autofocus[matches!(open, Open::Focused | Open::Refused { .. })]
                    aria-invalid=[marks.invalid] aria-describedby=[marks.described];
                button { "Add" }
            }
        }
    }
}

// What describes a todo's checkbox beside its title: its where, event and date,
// when it has them, so a screen reader hears them with it.
fn described_by(todo: &Todo, today: Date) -> Option<String> {
    let ids: Vec<String> = [
        todo.in_progress().then(|| format!("stage-{}", todo.id)),
        todo.at().map(|_| format!("place-{}", todo.id)),
        todo.own_event().map(|_| format!("event-{}", todo.id)),
        todo.starts_later(today)
            .map(|_| format!("starts-{}", todo.id)),
        todo.due.as_ref().map(|_| format!("due-{}", todo.id)),
        todo.repeat().map(|_| format!("repeat-{}", todo.id)),
        todo.amount.map(|_| format!("amount-{}", todo.id)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!ids.is_empty()).then(|| ids.join(" "))
}

// When a todo starts, while that's to come: "from 27 Jan", and ", due"
// when its due date follows, so that date is read as such, not the start's
// end. The id lets the checkbox be described by it.
pub fn starts_date(todo_id: i64, starts: Date, due_follows: bool, today: Date) -> Markup {
    html! {
        small id=(format!("starts-{todo_id}")) data-starts {
            "from " time datetime=(starts) { (dates::label(starts, today)) }
            @if due_follows { ", due" }
        }
    }
}

// When a todo is due, short ("30 Dec"); one not done by then says so, in
// words rather than only colour (data-overdue styles it), beside the
// <time>, whose content is the date alone. The id lets the checkbox be
// described by it, so a screen reader hears the date with the title.
pub fn due_date(todo_id: i64, due: Date, done: bool, today: Date) -> Markup {
    let overdue = !done && due < today;
    html! {
        small id=(format!("due-{todo_id}")) data-due data-overdue[overdue] {
            time datetime=(due) { (dates::label(due, today)) }
            @if overdue { ", overdue" }
        }
    }
}

// A Lucide icon from the sprite (assets/icons.svg), drawn in the text
// colour. Decoration: the button around it carries the name.
pub fn icon(content: &SiteContent, name: &str) -> Markup {
    let href = format!("{}#{name}", content.asset_href("icons.svg"));
    html! {
        // viewBox and a 1em size: drawn sensibly even without the stylesheet.
        svg aria-hidden="true" viewBox="0 0 24 24" width="1em" height="1em"
            fill="none" stroke="currentColor" stroke-width="2"
            stroke-linecap="round" stroke-linejoin="round" {
            use href=(href) {}
        }
    }
}

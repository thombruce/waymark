// Saved views' markup: the edit page and the fields.
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
use sherwood::form::Marks;
use sherwood::{SiteContent, page};

use super::model::{DONES, DUES, Draft};
use crate::todos::Refusal;

pub(super) fn edit_page(
    content: &SiteContent,
    id: i64,
    draft: &Draft,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let action = |verb: &str| format!("/views/{id}/{verb}");
    let body = html! {
        h1 { "Edit view" }
        form method="post" action=(action("edit")) {
            (fields(draft, problem))
            button { "Save" }
            " "
            a href=(format!("/views/{id}")) { "Cancel" }
        }
        form method="post" action=(action("delete")) {
            button aria-describedby="delete-note" { "Delete this view" }
            " "
            span id="delete-note" { "Its todos and tags stay." }
        }
    };
    (status, Html(page("Edit view", &body, content))).into_response()
}

// The view's fields: a refusal's message, then name, tags, when and done,
// the refused one marked and focused (else the name, when it's refused).
pub(super) fn fields(draft: &Draft, problem: Option<Refusal>) -> Markup {
    let name_marks = Marks::of(problem, "name");
    let tags_marks = Marks::of(problem, "tags");
    let due_marks = Marks::of(problem, "due");
    let done_marks = Marks::of(problem, "done");
    html! {
        @if let Some(problem) = problem {
            (sherwood::form::error(problem.field, problem.message))
        }
        label for="name" { "Name" }
        input id="name" name="name" value=(draft.name) required autocomplete="off"
            autofocus[name_marks.focus] aria-invalid=[name_marks.invalid] aria-describedby=[name_marks.described];
        label for="tags" { "Tags (optional; any of them, else everything)" }
        input id="tags" name="tags" value=(draft.tags) autocomplete="off" placeholder="ski-trip gear"
            autofocus[tags_marks.focus] aria-invalid=[tags_marks.invalid] aria-describedby=[tags_marks.described];
        label for="due" { "When" }
        select id="due" name="due"
            autofocus[due_marks.focus] aria-invalid=[due_marks.invalid] aria-describedby=[due_marks.described] {
            @for (value, label) in DUES {
                option value=(value) selected[draft.due.trim() == value] { (label) }
            }
        }
        label for="done" { "Done ones" }
        select id="done" name="done"
            autofocus[done_marks.focus] aria-invalid=[done_marks.invalid] aria-describedby=[done_marks.described] {
            @for (value, label) in DONES {
                option value=(value) selected[draft.done.trim() == value] { (label) }
            }
        }
    }
}

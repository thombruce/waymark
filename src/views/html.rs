// Saved views' markup: the edit page and the fields.
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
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
    let marked = |field: &str| {
        let refused = problem.filter(|p| p.field == field);
        (
            refused.is_some(),
            refused.map(|_| "true"),
            refused.map(|p| format!("{}-error", p.field)),
        )
    };
    let (name_focus, name_invalid, name_described) = marked("name");
    let (tags_focus, tags_invalid, tags_described) = marked("tags");
    let (due_focus, due_invalid, due_described) = marked("due");
    let (done_focus, done_invalid, done_described) = marked("done");
    html! {
        @if let Some(problem) = problem {
            div id=(format!("{}-error", problem.field)) role="alert" {
                ul { li { (problem.message) } }
            }
        }
        label for="name" { "Name" }
        input id="name" name="name" value=(draft.name) required autocomplete="off"
            autofocus[name_focus] aria-invalid=[name_invalid] aria-describedby=[name_described];
        label for="tags" { "Tags (optional; any of them, else everything)" }
        input id="tags" name="tags" value=(draft.tags) autocomplete="off" placeholder="ski-trip gear"
            autofocus[tags_focus] aria-invalid=[tags_invalid] aria-describedby=[tags_described];
        label for="due" { "When" }
        select id="due" name="due"
            autofocus[due_focus] aria-invalid=[due_invalid] aria-describedby=[due_described] {
            @for (value, label) in DUES {
                option value=(value) selected[draft.due.trim() == value] { (label) }
            }
        }
        label for="done" { "Done ones" }
        select id="done" name="done"
            autofocus[done_focus] aria-invalid=[done_invalid] aria-describedby=[done_described] {
            @for (value, label) in DONES {
                option value=(value) selected[draft.done.trim() == value] { (label) }
            }
        }
    }
}

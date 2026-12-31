// Kinds' markup: the places page's section and the edit page.
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
use sherwood::form::Marks;
use sherwood::{SiteContent, page};

use super::model::Kind;
use crate::todos::Refusal;

// The kinds of place, for the places page: each with its places, linking to
// its edit page.
pub fn section(kinds: &[(Kind, Vec<String>)]) -> Markup {
    html! {
        section aria-labelledby="kinds-heading" {
            h2 id="kinds-heading" { "Kinds of place" }
            @if kinds.is_empty() {
                p { "No kinds yet. Give a place one (\"supermarket\") on its edit page." }
            } @else {
                ul id="kinds" {
                    @for (kind, places) in kinds {
                        li {
                            a href=(format!("/kinds/{}/edit", kind.id)) { (kind.name) }
                            " "
                            small data-kind-places {
                                @if places.is_empty() {
                                    "No places yet."
                                } @else {
                                    (places.join(", "))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn edit_page(
    content: &SiteContent,
    id: i64,
    name: &str,
    problem: Option<Refusal>,
    status: StatusCode,
) -> Response {
    let action = |verb: &str| format!("/kinds/{id}/{verb}");
    let marks = Marks::when(problem.is_some(), "name");
    let body = html! {
        h1 { "Edit kind of place" }
        form method="post" action=(action("edit")) {
            @if let Some(problem) = problem {
                (sherwood::form::error("name", problem.message))
            }
            label for="name" { "Name" }
            input id="name" name="name" value=(name) required autocomplete="off" autofocus
                aria-invalid=[marks.invalid] aria-describedby=[marks.described];
            button { "Save" }
            " "
            a href="/places" { "Cancel" }
        }
        form method="post" action=(action("delete")) {
            button aria-describedby="delete-note" { "Delete this kind" }
            " "
            span id="delete-note" { "Places stop being it; its todos stay, without a kind." }
        }
    };
    let title = match name.trim() {
        "" => "Edit kind of place".to_owned(),
        name => format!("Edit: {name}"),
    };
    (status, Html(page(&title, &body, content))).into_response()
}

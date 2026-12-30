// The login page's form.
use maud::{Markup, html};

use crate::form;

// `problem` marks both fields, one message for an unknown name or a wrong
// password, so the form doesn't confirm which names exist.
pub(super) fn login(username: &str, next: &str, problem: Option<&str>) -> Markup {
    let invalid = problem.map(|_| "true");
    let described = problem.map(|_| form::error_id("login"));
    html! {
        h1 { "Log in" }
        form method="post" action="/login" {
            @if let Some(problem) = problem {
                (form::error("login", problem))
            }
            input type="hidden" name="next" value=(next);
            label for="username" { "Name" }
            input id="username" name="username" value=(username) required
                autocomplete="username" autofocus[problem.is_none()]
                aria-invalid=[invalid] aria-describedby=[described.as_deref()];
            label for="password" { "Password" }
            input id="password" name="password" type="password" required
                autocomplete="current-password" autofocus[problem.is_some()]
                aria-invalid=[invalid] aria-describedby=[described.as_deref()];
            button { "Log in" }
        }
    }
}

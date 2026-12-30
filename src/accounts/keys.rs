// The keys page, `/keys`: the SSH keys linked to the signed-in account, so
// it's signed in over SSH by key, and pasting another or removing one.
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{SiteContent, SshKey, page};

use super::Owner;
use super::store::{self, Linked};
use crate::db::{Pool, Refused};
use crate::form;
use crate::pages::Section;

const SECTION: Section = Section {
    heading: "SSH keys",
    back: ("/keys", "SSH keys"),
    log: "ssh keys",
};

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Paste {
    key: String,
}

// GET /keys
pub async fn show(State(pool): State<Pool>, owner: Owner, content: SiteContent) -> Response {
    render(&pool, owner, &content, StatusCode::OK, "", None).await
}

// POST /keys: link another, then back to the list.
pub async fn link(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Form(paste): Form<Paste>,
) -> Response {
    let refused = |problem: &str| {
        let status = StatusCode::UNPROCESSABLE_ENTITY;
        render(
            &pool,
            owner,
            &content,
            status,
            &paste.key,
            Some(problem.to_owned()),
        )
    };
    // Sherwood's message says what's wrong (not a key, or more than one).
    let key = match SshKey::parse(&paste.key) {
        Ok(key) => key,
        Err(problem) => {
            return refused(&format!("{problem} Paste a line of your .pub file.")).await;
        }
    };
    // RSA past 8192 bits can't sign in (russh can't verify it): not worth
    // linking. 2000 characters is well past an 8192-bit key's (~1,400).
    if key.openssh().len() > 2000 {
        return refused("That key is too long to sign in with. Try an ed25519 key.").await;
    }
    // ponytail: pasting a public key doesn't prove holding its private half,
    // and public keys are public (github.com/NAME.keys): an account can claim
    // another's key first, so its holder, over SSH, lands in that account
    // (and can't link it, nor learn who has). Harmless while accounts are
    // made by command; before sign-up opens, link by proof of possession
    // (connecting over SSH with the key and entering a code from this page,
    // which needs Sherwood to give a screen the verified, unlinked key).
    match store::link(&pool, owner, &key).await {
        Ok(()) => Redirect::to("/keys").into_response(),
        // One key, one account; not saying whose.
        Err(err) if err.is_unique_violation() => {
            refused("That key is already linked to an account.").await
        }
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

// POST /keys/{id}/delete: unlink one of this account's keys.
pub async fn unlink(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Path(id): Path<i64>,
) -> Response {
    match store::unlink(&pool, owner, id).await {
        Ok(true) => Redirect::to("/keys").into_response(),
        Ok(false) => SECTION.message(
            &content,
            StatusCode::NOT_FOUND,
            "That key isn't linked to your account.",
        ),
        Err(err) => SECTION.unavailable(&content, &err),
    }
}

async fn render(
    pool: &Pool,
    owner: Owner,
    content: &SiteContent,
    status: StatusCode,
    pasted: &str,
    problem: Option<String>,
) -> Response {
    match store::keys(pool, owner).await {
        Ok(keys) => {
            let body = body(&keys, pasted, problem.as_deref());
            (status, Html(page(SECTION.heading, &body, content))).into_response()
        }
        Err(err) => SECTION.unavailable(content, &err),
    }
}

fn body(keys: &[Linked], pasted: &str, problem: Option<&str>) -> Markup {
    let today = crate::dates::today();
    html! {
        h1 { (SECTION.heading) }
        p {
            "Link a key to see your list over SSH (" code { "ssh waymark…" } "). Only "
            "the public half: a line of your " code { ".pub" } " file."
        }
        @if keys.is_empty() {
            p { "No keys linked yet." }
        } @else {
            ul {
                @for key in keys {
                    li {
                        code { (key.fingerprint) } ", added "
                        time datetime=(key.added) { (crate::dates::label(key.added, today)) }
                        " "
                        form method="post" action={ "/keys/" (key.id) "/delete" } {
                            button.button-link aria-label={ "Remove " (key.fingerprint) } { "Remove" }
                        }
                    }
                }
            }
        }
        form method="post" action="/keys" {
            label for="key" { "Public key" }
            @if let Some(problem) = problem {
                (form::error("key", problem))
            }
            textarea id="key" name="key" required rows="3"
                placeholder="ssh-ed25519 AAAA… you@laptop"
                autofocus[problem.is_some()]
                aria-invalid=[problem.map(|_| "true")]
                aria-describedby=[problem.map(|_| form::error_id("key"))] { (pasted) }
            button { "Link key" }
        }
    }
}

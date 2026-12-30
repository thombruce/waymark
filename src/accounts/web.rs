// Logging in and out, the nav's account line, and sign-in required for
// Waymark's routes.
use axum::Form;
use axum::extract::{Query, Request};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{FrameRequest, Htmx, SiteContent, page};

use super::auth::AuthSession;
use super::html;
use super::model::{Credentials, after_login};
use crate::db::Pool;
use crate::pages::Section;

const SECTION: Section = Section {
    heading: "Log in",
    back: ("/", "Home"),
    log: "accounts",
};

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Then {
    next: String,
}

// GET /login (`?next=` where to go after). Signed in already: straight on.
pub async fn login_form(
    content: SiteContent,
    auth: AuthSession,
    Query(then): Query<Then>,
) -> Response {
    if auth.user().await.is_some() {
        return Redirect::to(after_login(&then.next)).into_response();
    }
    let body = html::login("", &then.next, None);
    Html(page("Log in", &body, &content)).into_response()
}

// POST /login, then on to `next` (else the list).
pub async fn login(
    content: SiteContent,
    auth: AuthSession,
    Form(creds): Form<Credentials>,
) -> Response {
    let username = creds.username.trim().to_owned();
    let next = after_login(&creds.next).to_owned();
    let user = match auth.authenticate(creds.clone()).await {
        Ok(Some(user)) => user,
        Ok(None) => {
            let body = html::login(&username, &creds.next, Some("Wrong name or password."));
            let page = page("Log in", &body, &content);
            return (StatusCode::UNPROCESSABLE_ENTITY, Html(page)).into_response();
        }
        Err(err) => return failed(&content, &err),
    };
    match auth.login(&user).await {
        Ok(()) => Redirect::to(&next).into_response(),
        Err(err) => failed(&content, &err),
    }
}

// POST /logout, then home.
pub async fn logout(content: SiteContent, auth: AuthSession) -> Response {
    match auth.logout().await {
        Ok(_) => Redirect::to("/").into_response(),
        Err(err) => failed(&content, &err),
    }
}

fn failed(content: &SiteContent, err: &dyn std::fmt::Display) -> Response {
    tracing::error!("{}: {err}", SECTION.log);
    SECTION.message(
        content,
        StatusCode::INTERNAL_SERVER_ERROR,
        crate::todos::UNAVAILABLE,
    )
}

// Waymark's routes are for its account holder: signed out, a page goes to
// the login (coming back after), and htmx is told to go there too (a
// whole-page visit, `HX-Redirect`), rather than swapping the login page
// into part of one.
pub async fn require_user(auth: AuthSession, hx: Htmx, req: Request, next: Next) -> Response {
    if auth.user().await.is_some() {
        return next.run(req).await;
    }
    let here = req
        .uri()
        .path_and_query()
        .map_or("/", axum::http::uri::PathAndQuery::as_str);
    let query = form_urlencoded::Serializer::new(String::new())
        .append_pair("next", here)
        .finish();
    let login = format!("/login?{query}");
    if hx.request {
        (StatusCode::UNAUTHORIZED, [("hx-redirect", login)]).into_response()
    } else {
        Redirect::to(&login).into_response()
    }
}

// The nav's account line: who's signed in and Log out, else Log in.
pub async fn nav(req: FrameRequest<Pool>) -> Option<Markup> {
    let auth = req.extension::<AuthSession>()?;
    let user = auth.user().await;
    Some(html! {
        @if let Some(user) = user {
            "Signed in as " strong { (user.username) } " · "
            form method="post" action="/logout" { button.button-link { "Log out" } }
        } @else {
            a href="/login" { "Log in" }
        }
    })
}

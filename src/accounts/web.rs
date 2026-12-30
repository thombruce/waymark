// Logging in and out, the nav's account line, and sign-in required for
// Waymark's routes.
use axum::Form;
use axum::body::HttpBody;
use axum::extract::{FromRequestParts, Query, Request};
use axum::http::header::{HOST, REFERER};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::{FrameRequest, Htmx, Retarget, SiteContent, page};
use tower_sessions::Session;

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

// POST /login, then on to `next` (else the list). A new session id every
// time, so a session planted before can't become this one.
pub async fn login(
    content: SiteContent,
    auth: AuthSession,
    session: Session,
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
        // Too many logins being checked at once: try again shortly.
        Err(axum_login::Error::Backend(super::auth::Error::Busy)) => {
            let body = html::login(&username, &creds.next, Some("Busy: try again in a moment."));
            let page = page("Log in", &body, &content);
            return (StatusCode::SERVICE_UNAVAILABLE, Html(page)).into_response();
        }
        Err(err) => return failed(&content, &err),
    };
    // Always, though axum-login gives one itself from signed out: it
    // doesn't over another's login, nor over a session whose account has
    // gone (no user, but its data kept).
    if let Err(err) = session.cycle_id().await {
        return failed(&content, &err);
    }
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
    // Back to this page after, for a GET; for a post (a tick, a save), to
    // the page it was posted from, as the post's own URL is POST-only.
    let back = if req.method() == Method::GET || req.method() == Method::HEAD {
        req.uri().path_and_query().map(|pq| pq.as_str().to_owned())
    } else {
        came_from(&req)
    };
    let login = back.map_or_else(
        || "/login".to_owned(),
        |back| {
            let query = form_urlencoded::Serializer::new(String::new())
                .append_pair("next", &back)
                .finish();
            format!("/login?{query}")
        },
    );
    if hx.request {
        (StatusCode::UNAUTHORIZED, [("hx-redirect", login)]).into_response()
    } else {
        Redirect::to(&login).into_response()
    }
}

// The path of the page a request came from (htmx's `HX-Current-URL`, else
// `Referer`), if it's on this site.
fn came_from(req: &Request) -> Option<String> {
    let headers = req.headers();
    // `Host`, else the URI's authority (HTTP/2 has no `Host`).
    let host = headers
        .get(HOST)
        .and_then(|host| host.to_str().ok())
        .or_else(|| {
            req.uri()
                .authority()
                .map(axum::http::uri::Authority::as_str)
        })?;
    let url = headers
        .get("hx-current-url")
        .or_else(|| headers.get(REFERER))?
        .to_str()
        .ok()?;
    let (_, rest) = url.split_once("://")?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    (authority == host).then(|| format!("/{path}"))
}

// With the database down, the session layer answers first, before any
// page renders: an empty 500, even for a content page or the stylesheet.
// This (outside it) puts the message there.
// For htmx, as the whole page (a fragment's target, a row, would get a
// page's nav and heading), as Sherwood shows its 404.
pub async fn outage(content: SiteContent, hx: Htmx, req: Request, next: Next) -> Response {
    let res = next.run(req).await;
    if res.status() != StatusCode::INTERNAL_SERVER_ERROR
        || res.body().size_hint().exact() != Some(0)
    {
        return res;
    }
    let page = SECTION.message(
        &content,
        StatusCode::INTERNAL_SERVER_ERROR,
        crate::todos::UNAVAILABLE,
    );
    if hx.fragment() {
        (Retarget::new("body", "innerHTML show:window:top"), page).into_response()
    } else {
        page
    }
}

// The nav's account line: who's signed in and Log out, else Log in.
pub async fn nav(req: FrameRequest<Pool>) -> Option<Markup> {
    let auth = req.extension::<AuthSession>()?;
    let user = auth.user().await;
    Some(html! {
        @if let Some(user) = user {
            "Signed in as " strong { (user.username) } " · "
            a href="/keys" { "SSH keys" } " · "
            form method="post" action="/logout" { button.button-link { "Log out" } }
        } @else {
            a href="/login" { "Log in" }
        }
    })
}

// The signed-in account, for a handler: its data is the only data it sees.
// A newtype, so it can't be passed where a todo's or a place's id goes, and
// made only here (from the session, or an SSH visitor's account), so a
// handler can't conjure one from a number. (Behind `private`, so there
// always is one; otherwise a 401.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner(pub(in crate::accounts) i64);

impl Owner {
    // Its id, for queries.
    pub const fn id(self) -> i64 {
        self.0
    }

    // ada, for tests (`testing::ADA`).
    #[cfg(test)]
    pub(crate) const fn for_tests(id: i64) -> Self {
        Self(id)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Owner {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let auth = parts
            .extensions
            .get::<AuthSession>()
            .cloned()
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let user = auth.user().await.ok_or(StatusCode::UNAUTHORIZED)?;
        Ok(Self(user.id))
    }
}

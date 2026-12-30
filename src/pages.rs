// A feature's message pages: something gone, the database unavailable, or
// any other line, each under the feature's heading with a way back.
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::html;
use sherwood::{SiteContent, page};

use crate::db;
use crate::todos::UNAVAILABLE;

#[derive(Clone, Copy)]
pub struct Section {
    // The page's heading and title.
    pub heading: &'static str,
    // Where "back" goes, and what it says.
    pub back: (&'static str, &'static str),
    // What a failure's log line starts with.
    pub log: &'static str,
}

impl Section {
    pub fn message(self, content: &SiteContent, status: StatusCode, text: &str) -> Response {
        let (href, label) = self.back;
        let body = html! {
            h1 { (self.heading) }
            p role="alert" { (text) }
            p { a href=(href) { (label) } }
        };
        (status, Html(page(self.heading, &body, content))).into_response()
    }

    // The database failed: logged, and said so.
    pub fn unavailable(self, content: &SiteContent, err: &db::Error) -> Response {
        tracing::error!("{}: {err}", self.log);
        self.message(content, StatusCode::INTERNAL_SERVER_ERROR, UNAVAILABLE)
    }
}

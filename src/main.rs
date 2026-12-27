//! Waymark: todos that know where and when, on Sherwood.
//!
//!   cargo run    # serve on :3000 (and SSH on :2222)

use include_dir::{Dir, include_dir};
use sherwood::Site;

static CONTENT: Dir = include_dir!("$CARGO_MANIFEST_DIR/content");

fn site() -> Site {
    Site::new(&CONTENT).htmx()
}

#[tokio::main]
async fn main() -> Result<(), sherwood::Error> {
    site().serve().await
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::site;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt; // for `oneshot`

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn home_is_served_boosted() -> TestResult {
        let site = site();
        let app = site.router(&site.load()?);
        let res = app
            .oneshot(Request::builder().uri("/").body(Body::empty())?)
            .await?;
        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await?;
        let body = String::from_utf8(bytes.to_vec())?;
        assert!(body.contains("<title>Waymark · Waymark</title>"), "{body}");
        assert!(body.contains(r#"<body hx-boost="true">"#), "{body}");
        Ok(())
    }
}

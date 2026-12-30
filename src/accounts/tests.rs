// Router tests: logging in and out, sign-in required, and the commands.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::Router;
use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use axum::http::{HeaderValue, StatusCode};
use tower::ServiceExt; // for `oneshot`

use crate::testing::*;

fn location(res: &axum::response::Response) -> Option<&str> {
    res.headers().get(LOCATION).and_then(|v| v.to_str().ok())
}

// Signed out, Waymark's pages go to the login and come back after; htmx is
// sent there as a whole-page visit; the site's content pages stay public.
#[tokio::test]
async fn signed_out_pages_go_to_the_login() -> TestResult {
    let app = signed_out(database().await?, None).await?;
    let res = app.clone().oneshot(get("/todos/3/edit?x=1")?).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        location(&res),
        Some("/login?next=%2Ftodos%2F3%2Fedit%3Fx%3D1")
    );
    let res = app
        .clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        res.headers().get("hx-redirect").map(HeaderValue::as_bytes),
        Some(&b"/login?next=%2Ftodos%2F1%2Fdone"[..])
    );
    let res = app.clone().oneshot(get("/")?).await?;
    assert_eq!(res.status(), StatusCode::OK);
    let page = body_string(res).await?;
    assert!(page.contains(r#"<a href="/login">Log in</a>"#), "{page}");
    Ok(())
}

// One message for a wrong password or an unknown name, both fields marked;
// right, on to `next` if it's this site's, else the list.
#[tokio::test]
async fn logging_in_says_little_and_goes_on() -> TestResult {
    let pool = database().await?;
    let app = signed_out(pool.clone(), None).await?;
    sign_in(&app, &pool, "ada").await?;
    for form in [
        "username=ada&password=wrong+horse",
        "username=bob&password=correct+horse",
    ] {
        let res = app.clone().oneshot(post("/login", form, false)?).await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(res.headers().get(SET_COOKIE).is_none());
        let page = body_string(res).await?;
        assert!(
            page.contains(r#"<div id="login-error" role="alert">Wrong name or password.</div>"#),
            "{page}"
        );
        assert_eq!(page.matches(r#"aria-describedby="login-error""#).count(), 2);
    }
    for (next, to) in [
        ("%2Fplaces%2F1", "/places/1"),
        ("%2F%2Fevil.example", "/todos"),
        ("%2F%5Cevil.example", "/todos"),
        ("https%3A%2F%2Fevil.example", "/todos"),
        ("", "/todos"),
    ] {
        let form = format!("username=ADA&password=correct+horse&next={next}");
        let res = app.clone().oneshot(post("/login", &form, false)?).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{next}");
        assert_eq!(location(&res), Some(to), "{next}");
    }
    Ok(())
}

// Signed in: the nav says who; logging out ends the session.
#[tokio::test]
async fn logging_out_ends_the_session() -> TestResult {
    let pool = database().await?;
    let app = signed_out(pool.clone(), None).await?;
    let cookie = sign_in(&app, &pool, "ada").await?;
    let with = |req: axum::http::Request<axum::body::Body>| with_cookie(req, &cookie);
    let res = app.clone().oneshot(with(get("/todos")?)).await?;
    assert_eq!(res.status(), StatusCode::OK);
    let page = body_string(res).await?;
    assert!(page.contains("Signed in as <strong>ada</strong>"), "{page}");
    let res = app
        .clone()
        .oneshot(with(post("/logout", "", false)?))
        .await?;
    assert_eq!(location(&res), Some("/"));
    let res = app.oneshot(with(get("/todos")?)).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    Ok(())
}

fn with_cookie(
    mut req: axum::http::Request<axum::body::Body>,
    cookie: &HeaderValue,
) -> axum::http::Request<axum::body::Body> {
    req.headers_mut().insert(COOKIE, cookie.clone());
    req
}

// The commands: a name taken (any case) or badly formed, or a short
// password, refused; a new password signs out the old one's sessions.
#[tokio::test]
async fn accounts_are_made_and_changed_by_command() -> TestResult {
    use crate::accounts::cli::run;
    let pool = database().await?;
    assert_eq!(
        run(&pool, "add-user", "ada", PASSWORD).await,
        Ok("Added ada.".to_owned())
    );
    assert_eq!(
        run(&pool, "add-user", "ADA", PASSWORD).await,
        Err("ADA is taken.".to_owned())
    );
    assert!(run(&pool, "add-user", "a d", PASSWORD).await.is_err());
    assert!(run(&pool, "add-user", "bob", "short").await.is_err());
    assert!(
        run(&pool, "set-password", "nobody", PASSWORD)
            .await
            .is_err()
    );
    assert!(run(&pool, "remove-user", "ada", PASSWORD).await.is_err());

    let app: Router = signed_out(pool.clone(), None).await?;
    let res = app
        .clone()
        .oneshot(post(
            "/login",
            "username=ada&password=correct+horse",
            false,
        )?)
        .await?;
    let cookie = res
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .ok_or("no cookie")?;
    let cookie = HeaderValue::from_str(cookie)?;
    run(&pool, "set-password", "ada", "another horse").await?;
    let res = app.oneshot(with_cookie(get("/todos")?, &cookie)).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    Ok(())
}

// Router tests: logging in and out, sign-in required, and the commands.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::Router;
use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use axum::http::{HeaderValue, StatusCode};
use tower::ServiceExt; // for `oneshot`

use crate::testing::*;
use sherwood::testing::BoxError;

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
    // A post's own URL is POST-only: back to the page it came from instead,
    // if that's this site, else just the login.
    let tick = |from: Option<&'static str>| -> Result<_, axum::http::Error> {
        let mut req = post("/todos/1/done", "done=on", true)?;
        req.headers_mut()
            .insert("host", HeaderValue::from_static("waymark.test"));
        if let Some(from) = from {
            req.headers_mut()
                .insert("hx-current-url", HeaderValue::from_static(from));
        }
        Ok(req)
    };
    for (from, to) in [
        (
            Some("https://waymark.test/places/2?x=1"),
            "/login?next=%2Fplaces%2F2%3Fx%3D1",
        ),
        (Some("https://evil.example/todos"), "/login"),
        (None, "/login"),
    ] {
        let res = app.clone().oneshot(tick(from)?).await?;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            res.headers()
                .get("hx-redirect")
                .and_then(|v| v.to_str().ok()),
            Some(to),
            "{from:?}"
        );
    }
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
    // Browsers drop tabs and newlines from a URL and read `\` as `/`.
    let hostile = [
        ("%2F%2Fevil.example", "/todos"),
        ("%2F%5Cevil.example", "/todos"),
        ("%2F%09%2Fevil.example", "/todos"),
        ("%2F%09%5Cevil.example", "/todos"),
        ("%2F%0A%2Fevil.example", "/todos"),
        ("https%3A%2F%2Fevil.example", "/todos"),
        ("javascript%3Aalert(1)", "/todos"),
        ("", "/todos"),
        ("%2Fplaces%2F1", "/places/1"),
    ];
    let mut cookie = None;
    for (next, to) in hostile {
        let form = format!("username=ADA&password=correct+horse&next={next}");
        let res = app.clone().oneshot(post("/login", &form, false)?).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{next}");
        assert_eq!(location(&res), Some(to), "{next}");
        cookie = res.headers().get(SET_COOKIE).cloned();
    }
    // Signed in, the login page goes straight on: by the same rule.
    let cookie = cookie.ok_or("no cookie")?;
    let cookie = HeaderValue::from_str(cookie.to_str()?.split(';').next().unwrap_or(""))?;
    for (next, to) in hostile {
        let res = app
            .clone()
            .oneshot(with_cookie(get(&format!("/login?next={next}"))?, &cookie))
            .await?;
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
        run(&pool, "add-user", "bob", "correct\thorse")
            .await
            .is_err()
    );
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
    let res = app
        .clone()
        .oneshot(with_cookie(get("/todos")?, &cookie))
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    // The new one logs in; the old one doesn't.
    let res = app
        .clone()
        .oneshot(post(
            "/login",
            "username=ada&password=another+horse",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let res = app
        .oneshot(post(
            "/login",
            "username=ada&password=correct+horse",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    Ok(())
}

// The cookie: host-only (`__Host-`), Secure, HttpOnly, Lax, for the whole
// site; saved on every request, so 30 days idle, not 30 days from login; a
// new id at every login, even over another's; holding no password hash.
#[tokio::test]
async fn the_session_cookie_is_tight_and_kept_fresh() -> TestResult {
    let pool = database().await?;
    let app = signed_out(pool.clone(), None).await?;
    let cookie = sign_in(&app, &pool, "ada").await?;
    let res = app
        .clone()
        .oneshot(with_cookie(get("/todos")?, &cookie))
        .await?;
    let set = res
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .ok_or("a visit didn't renew the session")?;
    assert!(set.starts_with("__Host-id="), "{set}");
    for part in [
        "Secure",
        "HttpOnly",
        "SameSite=Lax",
        "Path=/",
        "Max-Age=2592000",
    ] {
        assert!(set.split("; ").any(|p| p == part), "{part}: {set}");
    }
    crate::accounts::insert(&pool, "bob", PASSWORD_HASH.as_str()).await?;
    let login = post("/login", "username=bob&password=correct+horse", false)?;
    let res = app.oneshot(with_cookie(login, &cookie)).await?;
    let again = res
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .ok_or("no cookie")?;
    assert_ne!(again, cookie.to_str()?);
    let hashes = count(
        &pool,
        "SELECT COUNT(*) FROM sessions WHERE position('$argon2' in encode(data, 'escape')) > 0",
    )
    .await?;
    assert_eq!(hashes, 0);
    Ok(())
}

// With the database down, a page says so rather than an empty 500.
#[tokio::test]
async fn an_outage_says_so() -> TestResult {
    let pool = database().await?;
    let app = signed_out(pool.clone(), None).await?;
    let cookie = sign_in(&app, &pool, "ada").await?;
    pool.close().await;
    for uri in ["/todos", "/"] {
        let res = app.clone().oneshot(with_cookie(get(uri)?, &cookie)).await?;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR, "{uri}");
        let page = body_string(res).await?;
        assert!(page.contains(crate::todos::UNAVAILABLE), "{uri}: {page}");
    }
    // For htmx, as the whole page, not inside the row it targeted.
    let tick = with_cookie(post("/todos/1/done", "done=on", true)?, &cookie);
    let res = app.oneshot(tick).await?;
    assert_eq!(
        res.headers().get("hx-retarget").map(HeaderValue::as_bytes),
        Some(&b"body"[..])
    );
    Ok(())
}

// A plain post (no htmx) goes back to its `Referer`, if it's this site's.
#[tokio::test]
async fn a_signed_out_post_goes_back_to_its_page() -> TestResult {
    let app = signed_out(database().await?, None).await?;
    let mut req = post("/todos/1/done", "done=on", false)?;
    req.headers_mut()
        .insert("host", HeaderValue::from_static("waymark.test"));
    req.headers_mut().insert(
        "referer",
        HeaderValue::from_static("https://waymark.test/views/3"),
    );
    let res = app.oneshot(req).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&res), Some("/login?next=%2Fviews%2F3"));
    Ok(())
}

// Logging out ends the session even with other requests on it still going
// (each saves the session as it ends: an upsert would bring it back).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn logging_out_holds_with_requests_in_flight() -> TestResult {
    let pool = database().await?;
    let app = signed_out(pool.clone(), None).await?;
    for round in 0..5 {
        let cookie = sign_in(&app, &pool, &format!("ada{round}")).await?;
        let mut busy = tokio::task::JoinSet::new();
        for _ in 0..6 {
            let (app, cookie) = (app.clone(), cookie.clone());
            busy.spawn(async move {
                for _ in 0..20 {
                    let req = with_cookie(get("/style.css")?, &cookie);
                    app.clone().oneshot(req).await?;
                }
                Ok::<_, BoxError>(())
            });
        }
        let res = app
            .clone()
            .oneshot(with_cookie(post("/logout", "", false)?, &cookie))
            .await?;
        assert_eq!(location(&res), Some("/"));
        while let Some(done) = busy.join_next().await {
            done??;
        }
        let res = app
            .clone()
            .oneshot(with_cookie(get("/todos")?, &cookie))
            .await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "round {round}");
    }
    Ok(())
}

// A login over a session whose account has gone still gets a new id: the
// old cookie mustn't become the new login's.
#[tokio::test]
async fn a_login_over_a_gone_account_gets_a_new_session() -> TestResult {
    let pool = database().await?;
    let app = signed_out(pool.clone(), None).await?;
    let cookie = sign_in(&app, &pool, "ada").await?;
    exec(&pool, "DELETE FROM users WHERE username = 'ada'").await?;
    crate::accounts::insert(&pool, "bob", PASSWORD_HASH.as_str()).await?;
    let login = post("/login", "username=bob&password=correct+horse", false)?;
    let res = app.clone().oneshot(with_cookie(login, &cookie)).await?;
    let new = res
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .ok_or("no cookie")?;
    assert_ne!(new, cookie.to_str()?);
    let res = app.oneshot(with_cookie(get("/todos")?, &cookie)).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    Ok(())
}

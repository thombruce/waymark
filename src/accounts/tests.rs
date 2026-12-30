// Router tests: logging in and out, sign-in required, and the commands.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::Router;
use axum::http::header::{COOKIE, LOCATION, SET_COOKIE};
use axum::http::{HeaderValue, StatusCode};
use tower::ServiceExt; // for `oneshot`

use crate::db::Pool;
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
    // The keys page and its posts too.
    for req in [
        get("/keys")?,
        post("/keys", "key=x", false)?,
        post("/keys/1/delete", "", false)?,
    ] {
        let res = app.clone().oneshot(req).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert!(location(&res).is_some_and(|to| to.starts_with("/login")));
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
        run(&pool, "add-user", "cyd", PASSWORD).await,
        Ok("Added cyd.".to_owned())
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
    // The new account's password works.
    let res = app
        .clone()
        .oneshot(post(
            "/login",
            "username=cyd&password=correct+horse",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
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

// ada's: a todo (1), due today at a place (1, located: Kendal) of a kind
// (1), tagged +shop, with sub-tasks (2, 3: two, so a move has somewhere to
// go); a view (1) of the tag. And bob, signed in on the same database.
async fn ada_and_bob() -> Result<(Pool, Router, Router), BoxError> {
    let pool = database().await?;
    let ada = app_on(pool.clone()).await?;
    let bob = app_as(pool.clone(), None, "bob").await?;
    let today = crate::dates::today();
    for (uri, form) in [
        ("/todos", "title=Milk+%2Bshop".to_owned()),
        ("/todos/1/subtasks", "title=Oat".to_owned()),
        ("/todos/1/subtasks", "title=Rye".to_owned()),
        ("/places", "name=Tesco&address=Kendal".to_owned()),
        (
            "/places/1/edit",
            "name=Tesco&address=Kendal&new_kind=supermarket".to_owned(),
        ),
        (
            "/todos/1/edit",
            format!("title=Milk&due={today}&place=place%3A1&tags=shop"),
        ),
        ("/views", "name=Shop&tags=shop&due=any&done=sink".to_owned()),
    ] {
        let res = ada.clone().oneshot(post(uri, &form, false)?).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{uri}");
    }
    // Located (a GET, as a browser follows the redirect).
    ada.clone().oneshot(get("/places/1/locate")?).await?;
    let located = count(&pool, "SELECT COUNT(*) FROM places WHERE lat IS NOT NULL").await?;
    assert_eq!(located, 1, "the map's check needs her place on it");
    Ok((pool, ada, bob))
}

// What of ada's might show: none of it may, to bob.
const HERS: [&str; 7] = [
    "Milk",
    "Oat",
    "Rye",
    "Tesco",
    "Kendal",
    "supermarket",
    "Shop",
];

// Each account's data is its own: nothing of ada's shows to bob, by any
// page (each shows it to ada, so the check can fail); her ids are gone
// (404) to him.
#[tokio::test]
async fn another_accounts_data_is_out_of_sight() -> TestResult {
    let (_, ada, bob) = ada_and_bob().await?;
    for (uri, shows) in [
        ("/todos", "Milk"),
        ("/places", "Tesco"),
        ("/views", "Shop"),
        ("/calendar", "Milk"),
        ("/map", "Milk"),
        ("/places/1", "Milk"),
        ("/tags/shop", "Oat"),
        ("/views/1", "Oat"),
    ] {
        let hers = body_string(ada.clone().oneshot(get(uri)?).await?).await?;
        assert!(hers.contains(shows), "ada's {uri} lacks {shows}: {hers}");
        let page = body_string(bob.clone().oneshot(get(uri)?).await?).await?;
        for word in HERS {
            assert!(!page.contains(word), "bob's {uri} shows {word}: {page}");
        }
    }
    for uri in [
        "/todos/1/edit",
        "/todos/2/edit",
        "/todos/3/edit",
        "/places/1",
        "/places/1/edit",
        "/kinds/1/edit",
        "/views/1",
        "/views/1/edit",
        "/tags/shop",
    ] {
        let res = bob.clone().oneshot(get(uri)?).await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    Ok(())
}

// Nor can bob change any of it, by any route (plain or htmx), or see it in
// an answer; nor point at it from his own; and the same names are his.
#[tokio::test]
async fn another_accounts_data_is_out_of_reach() -> TestResult {
    let (pool, _, bob) = ada_and_bob().await?;
    let send = |req| bob.clone().oneshot(req);
    let before = snapshot(&pool, 1).await?;
    for (uri, form) in [
        ("/todos/1/done", "done=on"),
        ("/todos/1/edit", "title=Bob%27s&due=&place=&tags="),
        ("/todos/1/subtasks", "title=Bob%27s"),
        ("/todos/2/up", ""),
        ("/todos/2/down", ""),
        ("/todos/order", "order=2%2C1&parent=1"),
        ("/todos/1/delete", ""),
        ("/places/1/edit", "name=Bob%27s&address="),
        ("/places/1/locate", "pick=54.32%2C-2.74&address=Kendal"),
        ("/places/1/tick", "todo=1&done=on"),
        ("/places/1/delete", ""),
        ("/kinds/1/edit", "name=bobs"),
        ("/kinds/1/delete", ""),
        ("/views/1/edit", "name=Bob%27s&tags=&due=any&done=sink"),
        ("/views/1/tick", "todo=1&done=on"),
        ("/views/1/delete", ""),
        ("/tags/shop", "title=Bob%27s"),
        ("/tags/shop/tick", "todo=1&done=on"),
    ] {
        for htmx in [false, true] {
            let body = body_string(send(post(uri, form, htmx)?).await?).await?;
            for word in HERS {
                assert!(
                    !body.contains(word),
                    "{uri} (htmx {htmx}) answered {word}: {body}"
                );
            }
        }
    }
    assert_eq!(snapshot(&pool, 1).await?, before, "ada's rows changed");
    let made = count(&pool, "SELECT COUNT(*) FROM todos WHERE user_id = 2").await?;
    assert_eq!(made, 0, "bob's posts at her ids made nothing of his");

    // His own todo can't point at her place or kind: refused, as gone.
    send(post("/todos", "title=Bread", false)?).await?;
    for at in ["place%3A1", "kind%3A1"] {
        let form = format!("title=Bread&due=&place={at}&tags=");
        let res = send(post("/todos/4/edit", &form, false)?).await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{at}");
    }
    let pointed =
        "SELECT COUNT(*) FROM todos WHERE id = 4 AND (place_id IS NOT NULL OR kind_id IS NOT NULL)";
    assert_eq!(count(&pool, pointed).await?, 0);
    // Nor take her tag into a view.
    let res = send(post(
        "/views",
        "name=Mine&tags=shop&due=any&done=sink",
        false,
    )?)
    .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // The same names are his to use.
    for (uri, form) in [
        ("/places", "name=Tesco&address="),
        ("/views", "name=Shop&tags=&due=any&done=sink"),
        ("/todos", "title=Milk+%2Bshop"),
    ] {
        let res = send(post(uri, form, false)?).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{uri}");
    }
    let page = body_string(send(get("/tags/shop")?).await?).await?;
    assert!(page.contains("Milk"), "{page}");
    Ok(())
}

// Over SSH, an unrecognised visitor sees the sign-in line, not a list.
#[tokio::test]
async fn ssh_without_an_account_shows_nothing() -> TestResult {
    let pool = database().await?;
    crate::todos::insert(&pool, ADA, "Milk", None).await?;
    for text in [
        crate::todos::ssh::text(pool.clone(), None).await?,
        crate::calendar::text(pool.clone(), None).await?,
        crate::map::ssh::text(pool.clone(), None).await?,
    ] {
        let text = text.to_string();
        assert_eq!(text, crate::accounts::SSH_SIGN_IN, "{text}");
    }
    let refused = crate::todos::ssh::add(pool, None, "Bread".to_owned()).await?;
    assert!(matches!(refused, sherwood::Outcome::Rejected(_)));
    Ok(())
}

// Throwaway public keys (their private halves were deleted).
const ADA_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEqVBnoPef6uZ2TDN07MQeehaNnIlnEeIfrK9mdcg38c ada@laptop";
const BOB_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK/L5UvcznzqQh8xkabz3TieiweEYbk8Ub6S0Q7rPb66 bob@desk";

fn key_form(key: &str) -> String {
    form_urlencoded::Serializer::new(String::new())
        .append_pair("key", key)
        .finish()
}

// A key linked on the keys page signs its holder in over SSH, to their own
// list; one key is one account's; only its account can remove it.
#[tokio::test]
async fn linked_keys_sign_in_over_ssh() -> TestResult {
    let (pool, ada, bob) = ada_and_bob().await?;
    let send = |app: &Router, req| app.clone().oneshot(req);
    let who = |key: &str| {
        let pool = pool.clone();
        let key = sherwood::SshKey::parse(key);
        async move { Ok::<_, BoxError>(crate::accounts::ssh_identity(pool, key?).await?) }
    };
    assert_eq!(who(ADA_KEY).await?, None, "not linked yet");

    let res = send(&ada, post("/keys", "key=not+a+key", false)?).await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_string(res)
            .await?
            .contains("Paste a line of your .pub file.")
    );
    let res = send(&ada, post("/keys", &key_form(ADA_KEY), false)?).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let page = body_string(send(&ada, get("/keys")?).await?).await?;
    let fingerprint = sherwood::SshKey::parse(ADA_KEY)?.fingerprint().to_owned();
    assert!(page.contains(&fingerprint), "{page}");

    // Over SSH: her name, her account, her list.
    let name = who(ADA_KEY).await?;
    assert_eq!(name.as_deref(), Some("ada"));
    let owner = crate::accounts::ssh_owner(&pool, name.clone()).await?;
    assert_eq!(owner, Some(ADA));
    let list = crate::todos::ssh::text(pool.clone(), name)
        .await?
        .to_string();
    assert!(list.contains("Milk"), "{list}");
    assert_eq!(who(BOB_KEY).await?, None);

    // bob can't take her key, see it, or remove it.
    let res = send(&bob, post("/keys", &key_form(ADA_KEY), false)?).await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body_string(res).await?;
    assert!(page.contains("already linked"), "{page}");
    let page = body_string(send(&bob, get("/keys")?).await?).await?;
    assert!(
        page.contains("No keys linked yet."),
        "his list isn't hers: {page}"
    );
    let res = send(&bob, post("/keys/1/delete", "", false)?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(who(ADA_KEY).await?.as_deref(), Some("ada"));
    // His own is his.
    send(&bob, post("/keys", &key_form(BOB_KEY), false)?).await?;
    assert_eq!(who(BOB_KEY).await?.as_deref(), Some("bob"));

    // Removed, it signs no one in.
    let res = send(&ada, post("/keys/1/delete", "", false)?).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(who(ADA_KEY).await?, None);
    let page = body_string(send(&ada, get("/keys")?).await?).await?;
    assert!(page.contains("No keys linked yet."), "{page}");
    Ok(())
}

// A key too long to sign in with (RSA past 8192 bits, which russh can't
// verify) is refused at the field, not stored.
#[tokio::test]
async fn keys_too_long_to_sign_in_with_are_refused() -> TestResult {
    // An RSA-16384 key's shape (e = 65537, a made-up 2048-byte modulus).
    const LONG: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAIAQDAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAQ==";
    sherwood::SshKey::parse(LONG)?;
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let res = app.oneshot(post("/keys", &key_form(LONG), false)?).await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_string(res).await?.contains("too long to sign in with"));
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM ssh_keys").await?, 0);
    Ok(())
}

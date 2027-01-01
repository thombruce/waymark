// Router tests of Waymark's accounts on Sherwood's: its routes need
// signing in, each account's data is its own, and SSH shows an account only
// its own; Waymark's store keeps Sherwood's contracts. (Logging in and out,
// sessions, the cookie and the commands are Sherwood's, tested there.)
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::Router;
use axum::http::header::LOCATION;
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
    // Every page, so a route left without `signed_in` shows (its `Owner`
    // would still refuse it, but with a bare 401, not the login).
    for page in [
        "/todos",
        "/todos/1/edit",
        "/calendar",
        "/map",
        "/places",
        "/places/1",
        "/places/1/edit",
        "/places/1/locate",
        "/kinds/1/edit",
        "/tags/shop",
        "/views",
        "/views/1",
        "/views/1/edit",
        "/events",
        "/events/1",
        "/events/1/edit",
        "/board",
        "/keys",
    ] {
        let res = app.clone().oneshot(get(page)?).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{page}");
        let back = format!("/login?next={}", page.replace('/', "%2F"));
        assert_eq!(location(&res), Some(back.as_str()), "{page}");
    }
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
    // The keys page and its posts too (Sherwood's).
    for req in [
        get("/keys")?,
        post("/keys/code", "", false)?,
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

// Signed out, every post too, as htmx sends it, is told to go to the login
// (a route left without `signed_in` would get a bare 401, and htmx do
// nothing).
#[tokio::test]
async fn signed_out_posts_go_to_the_login() -> TestResult {
    let app = signed_out(database().await?, None).await?;
    for route in [
        "/todos",
        "/todos/1/done",
        "/todos/1/edit",
        "/todos/1/subtasks",
        "/todos/1/delete",
        "/todos/1/up",
        "/todos/1/down",
        "/todos/order",
        "/places",
        "/places/1/edit",
        "/places/1/locate",
        "/places/1/tick",
        "/places/1/delete",
        "/kinds/1/edit",
        "/kinds/1/delete",
        "/views",
        "/views/1/edit",
        "/views/1/tick",
        "/views/1/delete",
        "/tags/shop",
        "/tags/shop/tick",
        "/events",
        "/events/1/edit",
        "/events/1/delete",
        "/board/1/move",
        "/keys/code",
        "/keys/1/delete",
    ] {
        let res = app.clone().oneshot(post(route, "", true)?).await?;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{route}");
        let to = res
            .headers()
            .get("hx-redirect")
            .and_then(|v| v.to_str().ok());
        assert!(
            to.is_some_and(|to| to.starts_with("/login")),
            "{route}: {to:?}"
        );
    }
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
        (
            "/events",
            format!("title=Ski+trip&starts={today}&ends=&repeat_unit=&repeat_every=1&place=1"),
        ),
        (
            "/todos/1/edit",
            format!("title=Milk&due={today}&place=place%3A1&tags=shop&event=1"),
        ),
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
const HERS: [&str; 8] = [
    "Ski trip",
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
        ("/board", "Milk"),
        ("/places", "Tesco"),
        ("/views", "Shop"),
        ("/events", "Ski trip"),
        ("/events/1", "Milk"),
        ("/calendar", "Ski trip"),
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
        "/events/1",
        "/events/1/edit",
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
        ("/board/1/move", "to=doing"),
        ("/board/1/move", "to=done"),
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
        (
            "/events/1/edit",
            "title=Bob%27s&starts=2027-01-01&repeat_every=1",
        ),
        ("/events/1/delete", ""),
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
        crate::todos::ssh::text(crate::testing::ssh(&pool, None).await?).await?,
        crate::calendar::text(crate::testing::ssh(&pool, None).await?).await?,
        crate::map::ssh::text(crate::testing::ssh(&pool, None).await?).await?,
    ] {
        let text = text.to_string();
        assert_eq!(text, crate::accounts::SSH_SIGN_IN, "{text}");
    }
    let refused =
        crate::todos::ssh::add(crate::testing::ssh(&pool, None).await?, "Bread".to_owned()).await?;
    assert!(matches!(refused, sherwood::Outcome::Rejected(_)));
    Ok(())
}

// Throwaway public keys (their private halves were deleted).
const ADA_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEqVBnoPef6uZ2TDN07MQeehaNnIlnEeIfrK9mdcg38c ada@laptop";

// Waymark's store keeps what Sherwood relies on, against Postgres: names
// ignoring case (citext), each account's keys its own.
#[tokio::test]
async fn the_store_keeps_sherwoods_contracts() -> TestResult {
    let db = crate::accounts::Db(database().await?);
    sherwood::testing::accounts_contract(&db).await?;
    sherwood::testing::keys_contract(&db).await?;
    Ok(())
}

// A key linked to ada is her account over SSH: her list, from the account
// the key found, through the screen function as SSH calls it (Sherwood's
// `screen_context`, so `ssh_owner` is tested too).
#[tokio::test]
async fn a_linked_key_is_its_account_over_ssh() -> TestResult {
    use sherwood::accounts::{Account as _, KeyStore};
    let pool = database().await?;
    crate::todos::insert(&pool, ADA, "Milk", None).await?;
    let db = crate::accounts::Db(pool.clone());
    let key = sherwood::SshKey::parse(ADA_KEY)?;
    db.link_key(1, &key).await?;
    let found = db
        .by_fingerprint(key.fingerprint())
        .await?
        .ok_or("not found")?;
    assert_eq!(found.id(), 1);
    let list = crate::todos::ssh::text(crate::testing::ssh_for(&pool, Some(found)).await?)
        .await?
        .to_string();
    assert!(list.contains("Milk"), "{list}");
    // Another account sees its own (empty) list, not hers.
    add_account(&pool, "bob").await?;
    let his = crate::todos::ssh::text(crate::testing::ssh(&pool, Some("bob")).await?)
        .await?
        .to_string();
    assert!(!his.contains("Milk"), "{his}");
    Ok(())
}

// The keys page is Sherwood's, over Waymark's table: ada's key, dated.
#[tokio::test]
async fn the_keys_page_lists_an_accounts_keys() -> TestResult {
    use sherwood::accounts::KeyStore;
    let pool = database().await?;
    crate::accounts::Db(pool.clone())
        .link_key(1, &sherwood::SshKey::parse(ADA_KEY)?)
        .await?;
    let app = app_on(pool).await?;
    let page = body_string(app.oneshot(get("/keys")?).await?).await?;
    assert!(
        page.contains("SHA256:FqZGwxaxjutqYxIiGSam9zyvtX7umJkg1pjBJYf2gHM"),
        "{page}"
    );
    let today = crate::dates::label(crate::dates::today(), crate::dates::today());
    assert!(page.contains(&format!(", added {today}")), "{page}");
    Ok(())
}

// Over SSH, each key runs its own action (`todos::mount`'s, through
// Sherwood's `testing::act`), as ada; an anonymous visitor isn't offered
// them and sees the sign-in line on every screen.
#[tokio::test]
async fn the_terminals_keys_run_their_actions() -> TestResult {
    use sherwood::Outcome;
    use sherwood::testing::{act, screen};
    let pool = database().await?;
    let site = loaded(&pool).await?;
    let ada = || crate::testing::ssh(&pool, Some("ada"));
    let order =
        "SELECT string_agg(id::text, ',' ORDER BY position, id) FROM todos WHERE parent_id IS NULL";
    let order = || async {
        let ids: Option<String> = sqlx::query_scalar(order).fetch_one(&pool).await?;
        Ok::<_, BoxError>(ids.unwrap_or_default())
    };
    for (key, input) in [('a', "Milk"), ('a', "Bread"), ('s', "1 Oat")] {
        let outcome = act(&site, "/todos", key, ada().await?, input).await?;
        assert!(matches!(outcome, Outcome::Done), "{key} {input}");
    }
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM todos WHERE id = 3 AND parent_id = 1"
        )
        .await?,
        1
    );
    act(&site, "/todos", 'd', ada().await?, "1").await?;
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM todos WHERE id = 1 AND done").await?,
        1,
        "d ticks"
    );
    act(&site, "/todos", 'w', ada().await?, "2 2027-01-05").await?;
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM todos WHERE id = 2 AND due = '2027-01-05'"
        )
        .await?,
        1,
        "w dates"
    );
    assert_eq!(order().await?, "1,2");
    act(&site, "/todos", 'k', ada().await?, "2").await?;
    assert_eq!(order().await?, "2,1", "k moves up");
    act(&site, "/todos", 'j', ada().await?, "2").await?;
    assert_eq!(order().await?, "1,2", "j moves down");
    act(&site, "/todos", 'x', ada().await?, "2").await?;
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM todos WHERE id = 2").await?,
        0,
        "x deletes"
    );
    let list = screen(&site, "/todos", ada().await?).await?.to_string();
    assert!(list.contains("Milk"), "{list}");

    for key in ['a', 's', 'd', 'w', 'x', 'k', 'j'] {
        let anonymous = crate::testing::ssh(&pool, None).await?;
        assert!(
            act(&site, "/todos", key, anonymous, "1").await.is_err(),
            "{key} offered"
        );
    }
    for path in ["/todos", "/calendar", "/map"] {
        let text = screen(&site, path, crate::testing::ssh(&pool, None).await?).await?;
        assert_eq!(text.to_string(), crate::accounts::SSH_SIGN_IN, "{path}");
    }
    Ok(())
}

// Without `WAYMARK_LINK_KEYS` (a live site, until thombruce/sherwood#59),
// no keys page: the signed-in nav doesn't offer it and `/keys` is gone.
#[tokio::test]
async fn linking_keys_is_off_unless_asked_for() -> TestResult {
    let pool = database().await?;
    let sessions = crate::accounts::session_store(&pool).await?;
    let site = crate::site(pool.clone(), None, sessions, false);
    let app = site.router(&site.load()?);
    let cookie = sign_in(&app, &pool, "ada").await?;
    let with = |uri: &str| -> Result<_, BoxError> {
        let mut req = get(uri)?;
        req.headers_mut()
            .insert(axum::http::header::COOKIE, cookie.clone());
        Ok(req)
    };
    let page = body_string(app.clone().oneshot(with("/todos")?).await?).await?;
    assert!(page.contains("Signed in as <strong>ada</strong>"), "{page}");
    assert!(!page.contains(r#"href="/keys""#), "{page}");
    let res = app.oneshot(with("/keys")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

// Router tests: events listed by when they next are, added, refused,
// edited and deleted, at places; another account's out of reach.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::http::StatusCode;
use axum::http::header::LOCATION;
use tower::ServiceExt; // for `oneshot`

use crate::testing::*;

fn form(title: &str, starts: &str, ends: &str, unit: &str, place: &str) -> String {
    let title = title.replace(' ', "+").replace('\'', "%27");
    format!(
        "title={title}&starts={starts}&ends={ends}&repeat_unit={unit}&repeat_every=1&place={place}"
    )
}

// What's coming up, by when it next is (a yearly one's next year, if this
// year's is past), and what's past; each with when, how it repeats, where.
#[tokio::test]
async fn events_are_listed_by_when_they_next_are() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let page = body_string(app.clone().oneshot(get("/events")?).await?).await?;
    assert!(page.contains("No events yet"), "{page}");
    let today = crate::dates::today();
    let year = today.year();
    app.clone()
        .oneshot(post("/places", "name=Cairngorm&address=", false)?)
        .await?;
    for (title, starts, ends, unit, place) in [
        // Every year, from a past year: next is this year's or next.
        (
            "Mum's birthday",
            format!("{}-01-01", year - 30),
            String::new(),
            "year",
            "",
        ),
        (
            "Ski trip",
            format!("{}-02-03", year + 1),
            format!("{}-02-08", year + 1),
            "",
            "1",
        ),
        (
            "School play",
            format!("{}-06-01", year - 1),
            String::new(),
            "",
            "",
        ),
    ] {
        let res = app
            .clone()
            .oneshot(post(
                "/events",
                &form(title, &starts, &ends, unit, place),
                false,
            )?)
            .await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{title}");
    }
    let page = body_string(app.clone().oneshot(get("/events")?).await?).await?;
    let coming = page
        .split(r#"<ul id="coming">"#)
        .nth(1)
        .and_then(|rest| rest.split("</ul>").next())
        .unwrap_or_default();
    let past = page
        .split(r#"<ul id="past">"#)
        .nth(1)
        .and_then(|rest| rest.split("</ul>").next())
        .unwrap_or_default();
    assert!(
        coming.contains("Mum&#39;s birthday") || coming.contains("Mum's birthday"),
        "{page}"
    );
    assert!(coming.contains("↻ every year"), "{coming}");
    assert!(
        coming.contains("3 Feb") && coming.contains("8 Feb"),
        "a span: {coming}"
    );
    assert!(
        coming.contains(r#"at <a href="/places/1">Cairngorm</a>"#),
        "{coming}"
    );
    let birthday = coming.find("birthday").unwrap_or(usize::MAX);
    let trip = coming.find("Ski trip").unwrap_or(0);
    assert!(birthday < trip, "the birthday comes first: {coming}");
    assert!(
        past.contains("School play") && !coming.contains("School play"),
        "{page}"
    );

    let page = body_string(app.oneshot(get("/events/2")?).await?).await?;
    assert!(
        page.contains("<h1>Ski trip</h1>") && page.contains("Cairngorm"),
        "{page}"
    );
    Ok(())
}

// A bad draft is refused at its field; editing saves, a deleted place
// clears an event's (only that), and deleting an event leaves it gone.
#[tokio::test]
async fn events_are_checked_edited_and_deleted() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    for (draft, field) in [
        (form("Trip", "", "", "", ""), "starts"),
        (form("Trip", "2027-02-03", "2027-02-01", "", ""), "ends"),
        (form("", "2027-02-03", "", "", ""), "title"),
        (form("Trip", "2027-02-03", "", "", "99"), "place"),
        (
            "title=Trip&starts=2027-02-03&ends=&repeat_unit=fortnight&repeat_every=1&place="
                .to_owned(),
            "repeat_unit",
        ),
        (
            "title=Trip&starts=2027-02-03&ends=&repeat_unit=week&repeat_every=0&place=".to_owned(),
            "repeat_every",
        ),
        (form("Trip", "2027-02-03", "2027-02-12", "week", ""), "ends"),
    ] {
        let res = app.clone().oneshot(post("/events", &draft, false)?).await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{field}");
        let page = body_string(res).await?;
        assert!(
            page.contains(&format!(r#"id="{field}-error""#)),
            "{field}: {page}"
        );
    }
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM events").await?, 0);

    app.clone()
        .oneshot(post("/places", "name=Cairngorm&address=", false)?)
        .await?;
    app.clone()
        .oneshot(post(
            "/events",
            &form("Trip", "2027-02-03", "", "", "1"),
            false,
        )?)
        .await?;
    let res = app
        .clone()
        .oneshot(post(
            "/events/1/edit",
            &form("Ski trip", "2027-02-03", "2027-02-08", "", "1"),
            false,
        )?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/events/1")
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM events WHERE title = 'Ski trip' AND ends = '2027-02-08'"
        )
        .await?,
        1
    );
    app.clone()
        .oneshot(post("/places/1/delete", "", false)?)
        .await?;
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM events WHERE id = 1 AND place_id IS NULL AND user_id = 1"
        )
        .await?,
        1
    );

    let res = app
        .clone()
        .oneshot(post("/events/1/delete", "", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/events")
    );
    let res = app.clone().oneshot(get("/events/1")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let res = app
        .oneshot(post(
            "/events/1/edit",
            &form("Back", "2027-02-03", "", "", ""),
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

// Another account's place can't be an event's place.
#[tokio::test]
async fn an_event_is_only_at_its_own_accounts_places() -> TestResult {
    let pool = database().await?;
    let ada = app_on(pool.clone()).await?;
    let bob = app_as(pool.clone(), None, "bob").await?;
    ada.clone()
        .oneshot(post("/places", "name=Home&address=", false)?)
        .await?;
    let res = bob
        .oneshot(post(
            "/events",
            &form("Party", "2027-02-03", "", "", "1"),
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(count(&pool, "SELECT COUNT(*) FROM events").await?, 0);
    Ok(())
}

// The store's own writes are the account's: bob's update of ada's event
// changes nothing, whatever the handler checked first.
#[tokio::test]
async fn an_update_is_the_accounts_own() -> TestResult {
    let pool = database().await?;
    let ada = app_on(pool.clone()).await?;
    ada.oneshot(post(
        "/events",
        &form("Party", "2027-02-03", "", "", ""),
        false,
    )?)
    .await?;
    let bob = add_account(&pool, "bob").await?;
    let draft = super::model::Draft {
        title: "Bob's".to_owned(),
        starts: "2027-02-03".to_owned(),
        repeat_every: "1".to_owned(),
        ..super::model::Draft::default()
    };
    let checked = super::model::check(&draft, &[]).map_err(|_| "refused")?;
    assert!(!super::store::update(&pool, bob, 1, &checked).await?);
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM events WHERE title = 'Party'").await?,
        1
    );
    Ok(())
}

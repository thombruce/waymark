// Router tests: requests through the whole site, on a fresh database.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::http::StatusCode;
use tower::ServiceExt; // for `oneshot`

use crate::testing::*;

#[tokio::test]
async fn the_map_shows_a_days_todos_by_place() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let page = body_string(app.clone().oneshot(get("/map")?).await?).await?;
    assert!(page.contains("Nothing at a place this day."), "{page}");
    assert!(!page.contains(r#"id="map""#), "no pins, no map: {page}");

    let today = crate::dates::today();
    let tomorrow = today.next_day().ok_or("date")?;
    let overdue = today.previous_day().ok_or("date")?;
    crate::testing::exec(
        &pool,
        "INSERT INTO places (user_id, name, lat, lon) VALUES
            (1, 'Home', 54.3, -2.8), (1, 'Tesco', 54.32, -2.74), (1, 'Dentist', 54.33, -2.75),
            (1, 'Lost', NULL, NULL)",
    )
    .await?;
    for (title, due, place, done) in [
        ("Paint", None, 1, false),
        ("Milk", Some(today), 2, false),
        ("Bread", Some(overdue), 2, false),
        ("Eggs", Some(today), 2, true),
        ("Check-up", Some(tomorrow), 3, false),
        ("Wander", Some(today), 4, false),
    ] {
        let due = due.map_or_else(|| "NULL".to_owned(), |d| format!("'{d}'"));
        exec(
            &pool,
            &format!(
                "WITH t AS (INSERT INTO todos (user_id, title, due, done, position)
                     VALUES (1, '{title}', {due}, {done}, 0) RETURNING id)
                 INSERT INTO todo_places (user_id, todo_id, place_id) SELECT 1, id, {place} FROM t"
            ),
        )
        .await?;
    }

    // Today: the undated, today's and the overdue; not tomorrow's, the
    // done, or the unlocated place's.
    let page = body_string(app.clone().oneshot(get("/map")?).await?).await?;
    assert!(page.contains(r#"<li data-lat="54.3" data-lon="-2.8" data-when="any"><strong>Home</strong><ul><li><a href="/todos/1/edit">Paint</a> <small data-when="any">any time</small>"#), "{page}");
    assert!(
        page.contains(r#"data-when="overdue"><strong>Tesco</strong>"#),
        "{page}"
    );
    assert!(page.contains(r#"<small data-when="overdue">"#), "{page}");
    assert!(page.contains(">Milk</a>"), "{page}");
    for absent in ["Check-up", "Eggs", "Wander", "Lost"] {
        assert!(!page.contains(absent), "{absent}: {page}");
    }
    // The map spans every pin, any day.
    assert!(
        page.contains(r#"data-bounds="54.3,-2.8,54.33,-2.74""#),
        "{page}"
    );
    assert!(
        page.contains(r#"<script type="module" src="/assets/map.js?v="#),
        "{page}"
    );

    // Tomorrow: its todo and the undated; the overdue stays on today.
    let res = app
        .clone()
        .oneshot(get(&format!("/map?day={tomorrow}"))?)
        .await?;
    let page = body_string(res).await?;
    assert!(
        page.contains(r#"data-when="due"><strong>Dentist</strong>"#),
        "{page}"
    );
    assert!(page.contains("<strong>Home</strong>"), "{page}");
    assert!(!page.contains("Bread") && !page.contains("Milk"), "{page}");
    assert!(
        page.contains(&format!(r#"id="map-day" data-day="{tomorrow}""#)),
        "{page}"
    );
    assert!(
        page.contains(r#"<a id="day-today" href="/map">Today</a>"#),
        "{page}"
    );

    // A past day: its own todo, overdue now.
    let res = app
        .clone()
        .oneshot(get(&format!("/map?day={overdue}"))?)
        .await?;
    let page = body_string(res).await?;
    assert!(page.contains(r#"<small data-when="overdue">"#), "{page}");
    assert!(
        page.contains(">Bread</a>") && !page.contains("Milk"),
        "{page}"
    );
    // Today is marked on today's page, and never missing.
    let page = body_string(app.clone().oneshot(get("/map?day=nonsense")?).await?).await?;
    assert!(
        page.contains(r#"<a id="day-today" href="/map" aria-current="date">Today</a>"#),
        "{page}"
    );

    // A failed read answers in #map-day, so a step's swap shows it. (The
    // map's function gone, not the whole database: sessions need that.)
    crate::testing::exec(&pool, "DROP FUNCTION todo_rows").await?;
    let res = app.oneshot(get("/map")?).await?;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let page = body_string(res).await?;
    assert!(
        page.contains(r#"<div id="map-day"><p role="alert">"#),
        "{page}"
    );
    Ok(())
}

#[tokio::test]
async fn a_kinds_todos_are_at_every_place_of_it_on_the_map() -> TestResult {
    let (app, pool) = shops().await?;
    crate::todos::insert(&pool, crate::testing::ADA, "Milk", None).await?;
    crate::testing::exec(
        &pool,
        "INSERT INTO todo_kinds (user_id, todo_id, kind_id) VALUES (1, 1, 1)",
    )
    .await?;
    let page = body_string(app.oneshot(get("/map")?).await?).await?;
    // At both supermarkets, saying why; not at home.
    assert_eq!(page.matches(r#">Milk</a> <small data-when="any">any time</small> <small data-via>any supermarket</small>"#).count(), 2, "{page}");
    assert!(
        page.contains("<strong>Co-op</strong>") && page.contains("<strong>Tesco</strong>"),
        "{page}"
    );
    assert!(!page.contains("<strong>Home</strong>"), "{page}");
    // Places by name: Co-op (2) before Tesco (1).
    assert!(
        page.find("<strong>Co-op</strong>") < page.find("<strong>Tesco</strong>"),
        "{page}"
    );
    let text = crate::map::ssh::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
    let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
    assert_eq!(
        lines
            .iter()
            .filter(|l| l.ends_with("· any time · any supermarket"))
            .count(),
        2,
        "{lines:?}"
    );
    Ok(())
}

// Within a place: dated todos first, soonest first, then the undated, each
// in list order; a place missing either coordinate isn't on the map.
#[tokio::test]
async fn a_places_todos_come_by_date_then_list_order() -> TestResult {
    let (_, pool) = shops().await?;
    for title in ["Undated A", "Later", "Sooner", "Undated B", "Nowhere"] {
        crate::todos::insert(&pool, crate::testing::ADA, title, None).await?;
    }
    crate::testing::exec(
        &pool,
        "UPDATE todos SET due = '2099-02-01' WHERE title = 'Later';
         UPDATE todos SET due = '2099-01-01' WHERE title = 'Sooner';
         INSERT INTO places (user_id, name, lat) VALUES (1, 'No lon', 54.3);
         INSERT INTO todo_places (user_id, todo_id, place_id)
             SELECT 1, id, CASE WHEN title = 'Nowhere' THEN 4 ELSE 1 END FROM todos",
    )
    .await?;
    let stops = crate::todos::at_located_places(&pool, crate::testing::ADA).await?;
    let titles: Vec<&str> = stops.iter().map(|stop| stop.title.as_str()).collect();
    assert_eq!(titles, ["Sooner", "Later", "Undated A", "Undated B"]);
    Ok(())
}

// No scrubber: a day's links and its date field move about, the date
// sending itself once a change settles (with JS; `Show` without).
#[tokio::test]
async fn the_map_moves_by_day_not_by_scrubbing() -> TestResult {
    let (app, _) = shops().await?;
    let page = body_string(app.oneshot(get("/map")?).await?).await?;
    assert!(
        !page.contains(r#"type="range""#) && !page.contains("data-offset"),
        "{page}"
    );
    assert!(
        page.contains(r#"hx-trigger="submit, change delay:600ms""#)
            && page.contains("<button>Show</button>"),
        "{page}"
    );
    Ok(())
}

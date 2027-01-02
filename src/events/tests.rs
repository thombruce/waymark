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
    assert!(coming.contains("↻ every year</small>"), "{coming}");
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
        // Its own input marked, focused and described (`id="title"`, not
        // `title-error`'s).
        let tag = page
            .split(&format!(r#"id="{field}""#))
            .nth(1)
            .and_then(|rest| rest.split('>').next())
            .unwrap_or_default();
        assert!(
            tag.contains(&format!(
                r#"autofocus aria-invalid="true" aria-describedby="{field}-error""#
            )),
            "{field} marked: {tag}"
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
    let checked = super::model::check(&draft, &[], "GBP").map_err(|_| "refused")?;
    assert!(!super::store::update(&pool, bob, 1, &checked).await?);
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM events WHERE title = 'Party'").await?,
        1
    );
    Ok(())
}

// A todo is for an event, picked on its edit page: its sub-tasks are too,
// unless they pick their own; the event's page lists them, the list says
// what it's for, and deleting the event clears just the link.
#[tokio::test]
async fn todos_are_for_an_event() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    app.clone()
        .oneshot(post(
            "/events",
            &form("Ski trip", "2027-02-03", "", "", ""),
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post(
            "/events",
            &form("Party", "2027-03-03", "", "", ""),
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/todos", "title=Pack", false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/subtasks", "title=Skis", false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/subtasks", "title=Cake", false)?)
        .await?;
    let res = app
        .clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Pack&due=&place=&event=1",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    app.clone()
        .oneshot(post(
            "/todos/3/edit",
            "title=Cake&due=&place=&event=2",
            false,
        )?)
        .await?;

    let page = body_string(app.clone().oneshot(get("/events/1")?).await?).await?;
    let todos = page
        .split(r#"<ul id="event-todos">"#)
        .nth(1)
        .unwrap_or_default();
    assert!(
        todos.contains(">Pack<") && todos.contains("Skis (Pack)"),
        "{page}"
    );
    assert!(!todos.contains("Cake"), "a sub-task's own event: {page}");
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"for <a href="/events/1">Ski trip</a>"#),
        "{list}"
    );
    assert!(
        list.contains(r#"aria-describedby="event-1""#),
        "read with the checkbox: {list}"
    );
    let edit = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(
        edit.contains(r#"<option value="1" selected>Ski trip (3 Feb"#),
        "{edit}"
    );
    let sub = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(sub.contains(">Same as Pack (Ski trip)</option>"), "{sub}");
    // Cake has its own event: "Same as" still names its todo's.
    let cake = body_string(app.clone().oneshot(get("/todos/3/edit")?).await?).await?;
    assert!(cake.contains(">Same as Pack (Ski trip)</option>"), "{cake}");
    // Skis takes its todo's event, so says nothing of it on its row.
    assert!(!list.contains(r#"id="event-2""#), "only its own: {list}");

    app.clone()
        .oneshot(post("/events/1/delete", "", false)?)
        .await?;
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM todos WHERE event_id IS NULL").await?,
        2
    );
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM todos WHERE event_id = 2").await?,
        1
    );
    Ok(())
}

// A repeating todo's next copy, and its sub-tasks', stay for the event.
#[tokio::test]
async fn a_repeating_todos_next_copy_keeps_its_event() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    app.clone()
        .oneshot(post(
            "/events",
            &form("Ski trip", "2027-02-03", "", "", ""),
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/todos", "title=Wax+skis", false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/subtasks", "title=Buy+wax", false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/subtasks", "title=Book+lesson", false)?)
        .await?;
    app.clone()
        .oneshot(post(
            "/events",
            &form("Lessons", "2027-01-03", "", "", ""),
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post(
            "/todos/3/edit",
            "title=Book+lesson&due=&place=&event=2",
            false,
        )?)
        .await?;
    let edit = format!(
        "title=Wax+skis&due={today}&place=&repeat_from=due&repeat_every=1&repeat_unit=week&event=1"
    );
    app.clone()
        .oneshot(post("/todos/1/edit", &edit, false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM todos WHERE parent_id IS NULL AND event_id = 1"
        )
        .await?,
        2
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM todos WHERE title = 'Book lesson' AND event_id = 2"
        )
        .await?,
        2,
        "a sub-task's own event, copied"
    );
    // The sub-task's copy takes it from its todo.
    let page = body_string(app.oneshot(get("/events/1")?).await?).await?;
    assert_eq!(
        page.matches("Buy wax (Wax skis)").count(),
        1,
        "the current copy's: {page}"
    );
    Ok(())
}

// A todo can't be for another account's event, nor one not in the list.
#[tokio::test]
async fn a_todo_is_only_for_its_own_accounts_events() -> TestResult {
    let pool = database().await?;
    let ada = app_on(pool.clone()).await?;
    let bob = app_as(pool.clone(), None, "bob").await?;
    ada.oneshot(post(
        "/events",
        &form("Party", "2027-02-03", "", "", ""),
        false,
    )?)
    .await?;
    bob.clone()
        .oneshot(post("/todos", "title=Cake", false)?)
        .await?;
    for event in ["1", "x"] {
        let res = bob
            .clone()
            .oneshot(post(
                "/todos/1/edit",
                &format!("title=Cake&due=&place=&event={event}"),
                false,
            )?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{event}");
        let page = body_string(res).await?;
        assert!(page.contains(r#"id="event-error""#), "{page}");
    }
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM todos WHERE event_id IS NOT NULL"
        )
        .await?,
        0
    );
    Ok(())
}

// The picker lists events as /events does: coming up first, then past,
// latest first.
#[tokio::test]
async fn the_picker_lists_whats_coming_first() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool).await?;
    let year = crate::dates::today().year();
    for (title, starts) in [
        ("Older", format!("{}-05-01", year - 2)),
        ("Soon", format!("{}-05-01", year + 1)),
        ("Old", format!("{}-05-01", year - 1)),
    ] {
        app.clone()
            .oneshot(post("/events", &form(title, &starts, "", "", ""), false)?)
            .await?;
    }
    app.clone()
        .oneshot(post("/todos", "title=Cake", false)?)
        .await?;
    let page = body_string(app.oneshot(get("/todos/1/edit")?).await?).await?;
    let at = |title: &str| page.find(&format!(">{title} (")).unwrap_or(usize::MAX);
    assert!(at("Soon") < at("Old") && at("Old") < at("Older"), "{page}");
    Ok(())
}

// The calendar shows each day an event's on, repeats worked out, in the
// grid and the agenda, linking to its page; before the day's todos.
#[tokio::test]
async fn the_calendar_shows_events_on_their_days() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool).await?;
    let year = crate::dates::today().year() + 1;
    for (title, starts, ends, unit) in [
        (
            "Birthday",
            format!("{}-02-14", year - 40),
            String::new(),
            "year",
        ),
        (
            "Ski trip",
            format!("{year}-02-26"),
            format!("{year}-03-02"),
            "",
        ),
        (
            "Next year",
            format!("{}-02-01", year + 1),
            String::new(),
            "",
        ),
    ] {
        app.clone()
            .oneshot(post(
                "/events",
                &form(title, &starts, &ends, unit, ""),
                false,
            )?)
            .await?;
    }
    app.clone()
        .oneshot(post(
            "/todos",
            &format!("title=Wrap+present&due={year}-02-14"),
            false,
        )?)
        .await?;
    let page = body_string(
        app.clone()
            .oneshot(get(&format!("/calendar?month={year}-02"))?)
            .await?,
    )
    .await?;
    let agenda = page
        .split(r#"<section id="agenda""#)
        .nth(1)
        .unwrap_or_default();
    let day = |d: u8| {
        let at = format!(r#"<time datetime="{year}-02-{d:02}""#);
        agenda
            .split(&at)
            .nth(1)
            .and_then(|rest| rest.split("</li></ul></li>").next())
            .unwrap_or_default()
            .to_owned()
    };
    let valentines = day(14);
    assert!(
        valentines.contains(r#"<a href="/events/1">Birthday</a>"#),
        "{agenda}"
    );
    let (event, todo) = (valentines.find("Birthday"), valentines.find("Wrap present"));
    assert!(
        event.is_some() && event < todo,
        "events first: {valentines}"
    );
    for d in [26, 27, 28] {
        assert!(day(d).contains("Ski trip"), "{d}: {agenda}");
    }
    assert!(!agenda.contains("Next year"), "{agenda}");
    let grid = page
        .split(r#"<section id="agenda""#)
        .next()
        .unwrap_or_default();
    assert_eq!(
        grid.matches(r#"<a href="/events/2" title="Ski trip">"#)
            .count(),
        usize::from(time::Month::February.length(year) - 25),
        "the 26th to the month's end: {grid}"
    );
    // March has the trip's last two days.
    let march = body_string(
        app.oneshot(get(&format!("/calendar?month={year}-03"))?)
            .await?,
    )
    .await?;
    let grid = march
        .split(r#"<section id="agenda""#)
        .next()
        .unwrap_or_default();
    assert_eq!(grid.matches("/events/2").count(), 2, "{grid}");
    Ok(())
}

// An event's amount: income unless marked a cost (a salary, a concert);
// shown back on its form, in the list, on its page, on the calendar (grid
// and agenda) and over SSH; every occurrence has it.
#[tokio::test]
async fn events_carry_an_amount() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let send = |uri: &str, form: String| {
        let (app, uri) = (app.clone(), uri.to_owned());
        async move { Ok::<_, BoxError>(app.oneshot(post(&uri, &form, false)?).await?) }
    };
    let page = |uri: &str| {
        let (app, uri) = (app.clone(), uri.to_owned());
        async move { body_string(app.oneshot(get(&uri)?).await?).await }
    };
    // A monthly salary: no direction named, so income.
    let res = send(
        "/events",
        format!(
            "{}&amount=2400",
            form("Salary", &today.to_string(), "", "month", "")
        ),
    )
    .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let event = page("/events/1").await?;
    assert!(
        event.contains("<small data-amount>+£2,400.00</small>"),
        "{event}"
    );
    let list = page("/events").await?;
    assert!(
        list.contains("<small data-amount>+£2,400.00</small>"),
        "{list}"
    );
    let calendar = page("/calendar").await?;
    assert!(
        calendar.contains("<small data-amount>+£2,400.00</small>"),
        "{calendar}"
    );
    let next = today
        .replace_day(1)?
        .checked_add(time::Duration::days(40))
        .ok_or("date")?;
    let next_month = format!("{}-{:02}", next.year(), u8::from(next.month()));
    let later = page(&format!("/calendar?month={next_month}")).await?;
    assert!(
        later.contains("<small data-amount>+£2,400.00</small>"),
        "every occurrence: {later}"
    );
    let form_page = page("/events/1/edit").await?;
    assert!(
        form_page.contains(r#"name="amount" value="2400.00""#),
        "{form_page}"
    );
    assert!(
        form_page.contains(r#"value="income" checked"#),
        "{form_page}"
    );
    let text = crate::calendar::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
    let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
    assert!(
        lines.iter().any(|l| l == "  ◆ Salary · +£2,400.00"),
        "{lines:?}"
    );

    Ok(())
}

// An event's form: marked a cost, it says so; a bad amount refused at its
// field, the draft kept; edited, the new one saved.
#[tokio::test]
async fn an_events_amount_is_checked_and_edited() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool).await?;
    let today = crate::dates::today();
    let send = |uri: &str, form: String| {
        let (app, uri) = (app.clone(), uri.to_owned());
        async move { Ok::<_, BoxError>(app.oneshot(post(&uri, &form, false)?).await?) }
    };
    let page = |uri: &str| {
        let (app, uri) = (app.clone(), uri.to_owned());
        async move { body_string(app.oneshot(get(&uri)?).await?).await }
    };
    // A new one refused: its amount and direction kept, the error said once.
    let res = send(
        "/events",
        format!(
            "{}&amount=4.555&direction=cost",
            form("Concert", &today.to_string(), "", "", "")
        ),
    )
    .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = body_string(res).await?;
    assert!(
        refused.contains(r#"name="amount" value="4.555""#),
        "{refused}"
    );
    assert!(refused.contains(r#"value="cost" checked"#), "{refused}");
    assert_eq!(
        refused.matches(r#"id="amount-error""#).count(),
        1,
        "{refused}"
    );
    // With none, its edit form still offers income.
    send("/events", form("Party", &today.to_string(), "", "", "")).await?;
    let party = page("/events/1/edit").await?;
    assert!(party.contains(r#"value="income" checked"#), "{party}");
    // A concert, marked a cost; a bad amount refused at its field, the draft kept.
    send(
        "/events",
        format!(
            "{}&amount=45&direction=cost",
            form("Concert", &today.to_string(), "", "", "")
        ),
    )
    .await?;
    assert!(
        page("/events/2")
            .await?
            .contains("<small data-amount>£45.00</small>")
    );
    let res = send(
        "/events/2/edit",
        format!(
            "{}&amount=4.555&direction=cost",
            form("Concert", &today.to_string(), "", "", "")
        ),
    )
    .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = body_string(res).await?;
    assert!(
        refused.contains(r#"name="amount" value="4.555""#),
        "{refused}"
    );
    assert!(refused.contains(r#"value="cost" checked"#), "{refused}");
    assert_eq!(
        refused.matches(r#"id="amount-error""#).count(),
        1,
        "in its fieldset only: {refused}"
    );
    let fieldset = refused
        .split("<legend>Amount (optional)</legend>")
        .nth(1)
        .unwrap_or_default();
    assert!(
        fieldset.starts_with(r#"<div id="amount-error" role="alert">"#),
        "{refused}"
    );
    // Edited: the new amount saved.
    send(
        "/events/2/edit",
        format!(
            "{}&amount=50&direction=cost",
            form("Concert", &today.to_string(), "", "", "")
        ),
    )
    .await?;
    assert!(
        page("/events/2")
            .await?
            .contains("<small data-amount>£50.00</small>")
    );
    Ok(())
}

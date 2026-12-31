// Router tests: requests through the whole site, on a fresh database.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::http::header::LOCATION;
use axum::http::{HeaderValue, StatusCode};
use tower::ServiceExt; // for `oneshot`

use crate::testing::*;

#[tokio::test]
async fn saved_views_filter_by_tags_and_dates() -> TestResult {
    let (app, _pool) = trip().await?;
    assert_eq!(
        titles(&app).await?,
        ["Gloves", "Snacks", "Chalet", "Bills", "Bins", "Poles"]
    );
    // Tagged, within a week, done hidden: Gloves and its Snacks (its
    // tag and date); not Chalet (undated), Bins (later), Poles (done).
    let res = app
        .clone()
        .oneshot(post(
            "/views",
            "name=Trip&tags=%2Bski-trip&due=week&done=hide",
            false,
        )?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/views/1"[..])
    );
    let page = body_string(app.clone().oneshot(get("/views/1")?).await?).await?;
    assert_eq!(here_labels(&page), ["Gloves", "Snacks"]);
    assert!(
        page.contains(
            "<small data-summary>+ski-trip · due within a week · done ones hidden</small>"
        ),
        "{page}"
    );
    // Everything due today or overdue, done ones last.
    app.clone()
        .oneshot(post("/views", "name=Now&tags=&due=soon&done=sink", false)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/views/2")?).await?).await?;
    assert_eq!(here_labels(&page), ["Bills", "Poles"]);
    // Undated: Chalet (Snacks has Gloves's date).
    app.clone()
        .oneshot(post(
            "/views",
            "name=Someday&tags=&due=undated&done=sink",
            false,
        )?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/views/3")?).await?).await?;
    assert_eq!(here_labels(&page), ["Chalet"]);
    // Ticking on a view: its checklist again (Gloves now done: hidden).
    let res = app
        .clone()
        .oneshot(post("/views/1/tick", "todo=1&done=on", true)?)
        .await?;
    assert_eq!(here_labels(&body_string(res).await?), ["Snacks (Gloves)"]);
    // The views page lists them, by name; the nav has it.
    let page = body_string(app.oneshot(get("/views")?).await?).await?;
    assert!(page.contains(r#"<a href="/views/2">Now</a> <small data-summary>everything · due today or overdue · done ones last</small>"#), "{page}");
    assert!(page.contains(r#"<a href="/views">Views</a>"#), "{page}");
    Ok(())
}

#[tokio::test]
async fn saved_views_are_checked_edited_and_deleted() -> TestResult {
    let (app, _pool) = trip().await?;
    // An unknown tag (a typo) is refused, as are no name and options
    // not in the lists; the draft stays.
    for (form, message) in [
        (
            "name=Trip&tags=ski-tirp&due=any&done=sink",
            "Use tags you have",
        ),
        ("name=+&tags=&due=any&done=sink", "Add a name."),
        (
            "name=Trip&tags=&due=soonish&done=sink",
            "Pick when from the list.",
        ),
        (
            "name=Trip&tags=&due=any&done=keep",
            "Pick how done ones show",
        ),
    ] {
        let res = app.clone().oneshot(post("/views", form, false)?).await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{form}");
        assert!(body_string(res).await?.contains(message), "{form}");
    }
    let res = app
        .clone()
        .oneshot(post(
            "/views",
            "name=Trip&tags=ski-tirp&due=any&done=sink",
            false,
        )?)
        .await?;
    let page = body_string(res).await?;
    assert!(page.contains(r#"value="ski-tirp" autocomplete="off" placeholder="ski-trip gear" autofocus aria-invalid="true" aria-describedby="tags-error""#), "{page}");
    // Saved, then edited: its tags dropped (everything), renamed.
    app.clone()
        .oneshot(post(
            "/views",
            "name=Trip&tags=ski-trip&due=any&done=hide",
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/views", "name=Other&tags=&due=any&done=hide", false)?)
        .await?;
    let form = body_string(app.clone().oneshot(get("/views/1/edit")?).await?).await?;
    assert!(
        form.contains(r#"value="ski-trip""#) && form.contains(r#"<option value="hide" selected>"#),
        "{form}"
    );
    let res = app
        .clone()
        .oneshot(post(
            "/views/1/edit",
            "name=other&tags=&due=any&done=hide",
            false,
        )?)
        .await?;
    assert!(
        body_string(res)
            .await?
            .contains("You already have a view with that name.")
    );
    app.clone()
        .oneshot(post(
            "/views/1/edit",
            "name=All+open&tags=&due=any&done=hide",
            false,
        )?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/views/1")?).await?).await?;
    assert!(page.contains("<h1>All open</h1>"), "{page}");
    assert_eq!(
        here_labels(&page),
        ["Gloves", "Snacks", "Chalet", "Bills", "Bins"]
    );
    // Deleted: gone; its todos stay.
    app.clone()
        .oneshot(post("/views/1/delete", "", false)?)
        .await?;
    let res = app.clone().oneshot(get("/views/1")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(titles(&app).await?.len(), 6);
    Ok(())
}

#[tokio::test]
async fn views_by_date_keep_today_and_lose_the_gone() -> TestResult {
    let (app, pool) = trip().await?;
    // Week boundary: due in 7 days in, in 8 out.
    for (title, days) in [("Seven", 7), ("Eight", 8)] {
        let form = format!("title={title}&due={}", days_on(days)?);
        app.clone().oneshot(post("/todos", &form, false)?).await?;
    }
    // A sub-task tagged under an untagged todo: in a tag's view.
    app.clone()
        .oneshot(post(
            "/todos/3/subtasks",
            "title=Receipt+%2Bski-trip",
            false,
        )?)
        .await?;
    // Done before today (yesterday's Bills, ticked yesterday): off a
    // view by date; done today (Poles) stays, last.
    let yesterday = days_on(-1)?;
    exec(
        &pool,
        &format!("UPDATE todos SET done = true, done_on = '{yesterday}' WHERE id = 3"),
    )
    .await?;
    app.clone()
        .oneshot(post("/views", "name=Week&tags=&due=week&done=sink", false)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/views/1")?).await?).await?;
    // (Receipt, open under done Bills, has its overdue date: in, on its own.)
    assert_eq!(
        here_labels(&page),
        ["Gloves", "Snacks", "Receipt (Bills)", "Seven", "Poles"]
    );
    app.clone()
        .oneshot(post(
            "/views",
            "name=Trip&tags=ski-trip&due=any&done=hide",
            false,
        )?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/views/2")?).await?).await?;
    assert!(
        here_labels(&page).contains(&"Receipt (Bills)".to_owned()),
        "{page}"
    );

    // Hiding done ones, a tick takes the row away: the cursor goes to the
    // next row's checkbox.
    let res = app
        .clone()
        .oneshot(post("/views/2/tick", "todo=1&done=on", true)?)
        .await?;
    let list = body_string(res).await?;
    assert!(
        list.contains(r#"id="here-done-6" name="done" data-todo="6" autocomplete="off" autofocus"#),
        "{list}"
    );

    // Deleted elsewhere: a tick says so in the status line; an edit too,
    // whatever the draft.
    app.clone()
        .oneshot(post("/views/2/delete", "", false)?)
        .await?;
    let res = app
        .clone()
        .oneshot(post("/views/2/tick", "todo=2&done=on", true)?)
        .await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let retarget = res.headers().get("hx-retarget").map(HeaderValue::as_bytes);
    assert_eq!(retarget, Some(&b"#here-status"[..]));
    assert!(body_string(res).await?.starts_with("That view is gone."));
    let res = app
        .oneshot(post(
            "/views/2/edit",
            "name=&tags=&due=any&done=hide",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

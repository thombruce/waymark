// Router tests: requests through the whole site, on a fresh database.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::http::header::LOCATION;
use axum::http::{HeaderValue, StatusCode};
use tower::ServiceExt; // for `oneshot`

use crate::testing::*;

#[tokio::test]
async fn todos_are_tagged_as_they_are_added_and_edited() -> TestResult {
    let app = test_app().await?;
    // `+tag` words are tags; a number after + isn't one.
    app.clone()
        .oneshot(post(
            "/todos",
            "title=Buy+gloves+%2Bski-trip+%2Bbudget",
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/todos", "title=Call+%2B44+7700", false)?)
        .await?;
    assert_eq!(titles(&app).await?, ["Buy gloves", "Call +44 7700"]);
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(list.contains(r#"<small data-tags><a href="/tags/budget">+budget</a> <a href="/tags/ski-trip">+ski-trip</a></small>"#), "{list}");
    // Only tags: no title.
    let res = app
        .clone()
        .oneshot(post("/todos", "title=%2Bski-trip", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // The edit page: its tags, changed; not-words refused.
    let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(
        form.contains(r#"id="tags" name="tags" value="budget ski-trip""#),
        "{form}"
    );
    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Buy+gloves&due=&place=&tags=%2Bski-trip%2C+gear",
            false,
        )?)
        .await?;
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(
            r#"<a href="/tags/gear">+gear</a> <a href="/tags/ski-trip">+ski-trip</a></small>"#
        ),
        "{list}"
    );
    let res = app
        .clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Buy+gloves&due=&place=&tags=ski+trip%21",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let form = body_string(res).await?;
    assert!(
        form.contains(r#"autofocus aria-invalid="true" aria-describedby="tags-error""#),
        "{form}"
    );
    Ok(())
}

#[tokio::test]
async fn a_tag_has_a_page_of_its_todos() -> TestResult {
    let app = groceries().await?;
    // Groceries tagged (its sub-tasks with it); Post the letter's own
    // sub-task tagged on its own.
    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Pick+up+groceries&due=&place=&tags=weekend",
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/todos/4/subtasks", "title=Stamps+%2BWeekend", false)?)
        .await?;
    // Any case finds it, as stored.
    let page = body_string(app.clone().oneshot(get("/tags/WEEKEND")?).await?).await?;
    assert!(page.contains("<h1>+weekend</h1>"), "{page}");
    assert_eq!(
        here_labels(&page),
        [
            "Pick up groceries",
            "Milk",
            "Bread",
            "Stamps (Post the letter)"
        ]
    );
    assert!(
        page.contains(r#"<section id="here" hx-post="/tags/weekend/tick""#),
        "{page}"
    );
    // Ticking there: the checklist again, the done sinking.
    let res = app
        .clone()
        .oneshot(post("/tags/weekend/tick", "todo=1&done=on", true)?)
        .await?;
    assert_eq!(
        here_labels(&body_string(res).await?),
        [
            "Stamps (Post the letter)",
            "Pick up groceries",
            "Milk",
            "Bread"
        ]
    );
    // Adding there: tagged with it (and any typed).
    let res = app
        .clone()
        .oneshot(post("/tags/weekend", "title=Wash+the+car+%2Bcar", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/tags/weekend?adding=1"[..])
    );
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"<a href="/tags/car">+car</a> <a href="/tags/weekend">+weekend</a>"#),
        "{list}"
    );
    let res = app.oneshot(get("/tags/nope")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn tags_go_with_a_repeating_todo_and_over_ssh() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    crate::todos::ssh::add(
        crate::testing::ssh(&pool, Some("ada")).await?,
        "Water the plants +home".to_owned(),
    )
    .await?;
    let form = "title=Water+the+plants&due=&place=&tags=home&repeat_from=done&repeat_every=1&repeat_unit=week";
    app.clone()
        .oneshot(post("/todos/1/edit", form, false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", false)?)
        .await?;
    let text = crate::todos::ssh::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
    let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("#2 ☐ Water the plants") && l.ends_with("+home")),
        "{lines:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_tags_page_adds_only_to_a_tag_and_says_what_was_wrong() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    app.clone()
        .oneshot(post("/todos", "title=Gloves+%2Bski-trip", false)?)
        .await?;
    // Not a tag (no such one, or not a name): nothing made.
    for path in [
        "/tags/foo%20bar",
        "/tags/caf%C3%A9",
        "/tags/nope",
        "/tags/a%00b",
    ] {
        let res = app.clone().oneshot(get(path)?).await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
        let res = app.clone().oneshot(post(path, "title=Wax", false)?).await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
        let res = app
            .clone()
            .oneshot(post(&format!("{path}/tick"), "todo=1&done=on", false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let tags: i64 = crate::testing::count(&pool, "SELECT COUNT(*) FROM tags").await?;
    assert_eq!(tags, 1);
    let open: i64 =
        crate::testing::count(&pool, "SELECT COUNT(*) FROM todos WHERE NOT done").await?;
    assert_eq!(open, 1);
    // A refused title: the page again, the message at the field, the
    // draft kept.
    let res = app
        .clone()
        .oneshot(post("/tags/ski-trip", "title=%2Bgear", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body_string(res).await?;
    assert!(
        page.contains(r#"<div id="title-error" role="alert">Add a title as well as tags.</div>"#),
        "{page}"
    );
    assert!(page.contains(r#"value="+gear" required maxlength="1000" autocomplete="off" autofocus aria-invalid="true" aria-describedby="title-error""#), "{page}");
    // After an add, the cursor back in the field.
    let page = body_string(app.clone().oneshot(get("/tags/ski-trip?adding=1")?).await?).await?;
    assert!(page.contains(r#"autocomplete="off" autofocus>"#), "{page}");

    // More than twenty tags in a title: refused, on the list and over
    // SSH; "café" isn't a tag, so it stays in the title.
    let many = (0..21)
        .map(|n| format!("%2Bt{n}"))
        .collect::<Vec<_>>()
        .join("+");
    let res = app
        .clone()
        .oneshot(post("/todos", &format!("title=x+{many}"), false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(body_string(res).await?.contains("Keep it to 20 tags."));
    let refused = crate::todos::ssh::add(
        crate::testing::ssh(&pool, Some("ada")).await?,
        "+tags".to_owned(),
    )
    .await?;
    assert!(matches!(refused, sherwood::Outcome::Rejected(_)));
    app.clone()
        .oneshot(post("/todos", "title=Coffee+%2Bcaf%C3%A9", false)?)
        .await?;
    assert_eq!(titles(&app).await?, ["Gloves", "Coffee +café"]);
    // A sub-task over SSH takes its +tags too.
    crate::todos::ssh::subtask(
        crate::testing::ssh(&pool, Some("ada")).await?,
        "1 Wax +gear".to_owned(),
    )
    .await?;
    let page = body_string(app.oneshot(get("/tags/gear")?).await?).await?;
    assert_eq!(here_labels(&page), ["Wax (Gloves)"]);
    Ok(())
}

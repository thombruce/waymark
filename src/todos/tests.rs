// Router tests: requests through the whole site, on a fresh database.
// Then unit tests of the model and store.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::{HeaderValue, StatusCode};
use tower::ServiceExt; // for `oneshot`

use super::validate;
use crate::testing::*;

#[tokio::test]
async fn home_is_served_boosted() -> TestResult {
    let app = test_app().await?;
    let res = app.oneshot(get("/")?).await?;
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_string(res).await?;
    assert!(body.contains("<title>Waymark · Waymark</title>"), "{body}");
    assert!(body.contains(r#"<body hx-boost="true">"#), "{body}");
    assert!(body.contains(r#"<a href="/todos">Todos</a>"#), "{body}");
    Ok(())
}

#[tokio::test]
async fn adding_redirects_or_answers_with_the_list() -> TestResult {
    let app = test_app().await?;
    assert!(
        body_string(app.clone().oneshot(get("/todos")?).await?)
            .await?
            .contains("Nothing to do.")
    );

    // A plain form post redirects back (post/redirect/get).
    let res = app
        .clone()
        .oneshot(post("/todos", "title=+Milk+", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        res.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/todos")
    );

    // htmx gets the list section alone, with an empty form.
    let res = app
        .clone()
        .oneshot(post("/todos", "title=Paint+ceiling", true)?)
        .await?;
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_string(res).await?;
    assert!(body.starts_with(r#"<section id="todos">"#), "{body}");
    assert!(!body.contains("<html"), "{body}");
    assert!(body.contains(r#"value="""#), "{body}");
    assert!(body.contains("autofocus"), "ready for the next: {body}");

    assert_eq!(titles(&app).await?, ["Milk", "Paint ceiling"]);

    // A `+word` is part of the title (no tags).
    app.clone()
        .oneshot(post("/todos", "title=Bread+%2Bshop", false)?)
        .await?;
    assert_eq!(
        titles(&app).await?,
        ["Milk", "Paint ceiling", "Bread +shop"]
    );
    Ok(())
}

#[tokio::test]
async fn a_blank_title_is_refused_with_a_message() -> TestResult {
    let app = test_app().await?;
    for htmx in [false, true] {
        let res = app
            .clone()
            .oneshot(post("/todos", "title=+++", htmx)?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_string(res).await?;
        // The message alone in its alert, which the field names.
        assert!(
            body.contains(r#"<div id="title-error" role="alert">Add a title.</div>"#),
            "{body}"
        );
        assert!(body.contains(r#"aria-invalid="true""#), "{body}");
        assert!(body.contains(r#"aria-describedby="title-error""#), "{body}");
        assert_eq!(body.contains("<html"), !htmx, "page or fragment: {body}");
    }
    assert!(titles(&app).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn ticking_and_deleting_answer_with_the_item() -> TestResult {
    let app = test_app().await?;
    app.clone()
        .oneshot(post("/todos", "title=Milk", false)?)
        .await?;

    // Ticking sends done=on (htmx on change); htmx gets the item, its
    // checkbox ticked and labelled by the title.
    let res = app
        .clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    let body = body_string(res).await?;
    assert!(
        body.starts_with(r#"<li id="todo-1" data-id="1">"#),
        "{body}"
    );
    assert!(
        body.contains(
            r#"<input type="checkbox" id="done-1" name="done" checked autocomplete="off">"#
        ),
        "{body}"
    );
    assert!(
        body.contains(r#"<label for="done-1"><s>Milk</s></label>"#),
        "{body}"
    );
    // The same post again leaves it ticked: set, not toggled.
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        page.contains(r#"name="done" checked autocomplete"#),
        "{page}"
    );
    // Unticked, by plain form (no field sent), redirects back.
    let res = app
        .clone()
        .oneshot(post("/todos/1/done", "", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let page = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        page.contains(r#"id="done-1" name="done" autocomplete"#),
        "{page}"
    );
    assert!(!page.contains("<s>Milk</s>"), "unticked, unstruck: {page}");

    // Deleting answers htmx with the list, focus back in the form (the
    // button pressed is gone).
    let res = app
        .clone()
        .oneshot(post("/todos/1/delete", "", true)?)
        .await?;
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_string(res).await?;
    assert!(body.starts_with(r#"<section id="todos">"#), "{body}");
    assert!(body.contains("autofocus"), "{body}");
    assert!(titles(&app).await?.is_empty());
    // Ticking a todo that's gone answers with the list as it is, aimed
    // at the list (not the row it was sent from).
    let res = app
        .clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    assert_eq!(
        res.headers().get("hx-retarget").map(HeaderValue::as_bytes),
        Some(&b"#todos"[..])
    );
    assert!(
        body_string(res)
            .await?
            .starts_with(r#"<section id="todos">"#)
    );
    Ok(())
}

#[tokio::test]
async fn todos_move_up_and_down_but_not_past_the_ends() -> TestResult {
    let app = test_app().await?;
    for title in ["A", "B", "C"] {
        app.clone()
            .oneshot(post("/todos", &format!("title={title}"), false)?)
            .await?;
    }
    app.clone().oneshot(post("/todos/3/up", "", false)?).await?;
    assert_eq!(titles(&app).await?, ["A", "C", "B"]);
    let res = app
        .clone()
        .oneshot(post("/todos/1/down", "", true)?)
        .await?;
    let body = body_string(res).await?;
    // Focus stays on the button pressed (by id), not the add form.
    assert!(!body.contains("autofocus"), "{body}");
    assert!(body.contains(r#"id="down-1""#), "{body}");
    assert_eq!(titles(&app).await?, ["C", "A", "B"]);
    // At the ends, nothing moves.
    app.clone().oneshot(post("/todos/3/up", "", false)?).await?;
    app.clone()
        .oneshot(post("/todos/2/down", "", false)?)
        .await?;
    assert_eq!(titles(&app).await?, ["C", "A", "B"]);
    Ok(())
}

#[tokio::test]
async fn database_failures_answer_htmx_where_the_message_fits() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    app.clone()
        .oneshot(post("/todos", "title=Milk", false)?)
        .await?;
    crate::testing::exec(&pool, "DROP TABLE todos CASCADE").await?;

    // Every failure goes to the status line, leaving the list, a row
    // with its sub-tasks, and a draft.
    for uri in [
        "/todos/1/done",
        "/todos/1/subtasks",
        "/todos",
        "/todos/1/up",
        "/todos/1/delete",
    ] {
        let res = app.clone().oneshot(post(uri, "title=Eggs", true)?).await?;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR, "{uri}");
        let header = |name: &str| res.headers().get(name).and_then(|v| v.to_str().ok());
        assert_eq!(header("hx-retarget"), Some("#todo-status"), "{uri}");
        assert_eq!(header("hx-reswap"), Some("innerHTML"), "{uri}");
    }
    Ok(())
}

#[tokio::test]
async fn dragging_sets_the_whole_order() -> TestResult {
    let app = test_app().await?;
    for title in ["A", "B", "C", "D"] {
        app.clone()
            .oneshot(post("/todos", &format!("title={title}"), false)?)
            .await?;
    }
    // htmx gets the list, without stealing focus to the form.
    let res = app
        .clone()
        .oneshot(post("/todos/order", "order=3,1,4,2", true)?)
        .await?;
    let body = body_string(res).await?;
    assert!(body.starts_with(r#"<section id="todos">"#), "{body}");
    assert!(!body.contains("autofocus"), "{body}");
    assert_eq!(titles(&app).await?, ["C", "A", "D", "B"]);

    // Unknown, repeated and junk ids are ignored; todos the page didn't
    // list (added elsewhere) follow in their current order.
    let res = app
        .clone()
        .oneshot(post("/todos/order", "order=2,99,2,x,1", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(titles(&app).await?, ["B", "A", "C", "D"]);
    Ok(())
}

#[tokio::test]
async fn the_list_loads_its_drag_script_and_hides_handles() -> TestResult {
    let app = test_app().await?;
    app.clone()
        .oneshot(post("/todos", "title=Milk", false)?)
        .await?;
    let body = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    let attr = |name: &str| -> Option<String> {
        let rest = body.split(&format!(r#"{name}=""#)).nth(1)?;
        rest.split('"').next().map(str::to_owned)
    };
    let script = attr(r#"<script type="module" src"#).ok_or("no drag script")?;
    let library = attr("data-sortable").ok_or("no library URL")?;
    assert!(script.starts_with("/assets/todos.js?v="), "{script}");
    assert!(
        library.starts_with("/assets/vendor/sortable.esm.js?v="),
        "{library}"
    );
    // The handle needs the script, so it starts hidden.
    assert!(
        body.contains(r#"<span data-handle="list" hidden"#),
        "{body}"
    );
    // Icons come from the sprite, fingerprinted; the stylesheet follows
    // Drizzle's.
    assert!(
        body.contains(r#"<use href="/assets/icons.svg?v="#),
        "{body}"
    );
    assert!(
        body.contains(r#"<link rel="stylesheet" href="/assets/waymark.css?v="#),
        "{body}"
    );
    for uri in [script, library] {
        let res = app.clone().oneshot(get(&uri)?).await?;
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        let kind = res
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok());
        assert_eq!(kind, Some("text/javascript; charset=utf-8"), "{uri}");
    }
    Ok(())
}

#[tokio::test]
async fn todos_can_be_due_and_show_when_overdue() -> TestResult {
    let app = test_app().await?;
    // Due long ago, and far ahead; one without a date.
    for form in [
        "title=Renew+passport&due=2001-01-02",
        "title=Plant+bulbs&due=2099-10-01",
        "title=Milk&due=",
    ] {
        let res = app.clone().oneshot(post("/todos", form, false)?).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{form}");
    }
    let page = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        page.contains(
            r#"<small id="due-1" data-due data-overdue><time datetime="2001-01-02">2 Jan 2001</time>, overdue</small>"#
        ),
        "{page}"
    );
    assert!(
        page.contains(r#"<time datetime="2099-10-01">1 Oct 2099</time>"#),
        "{page}"
    );
    assert_eq!(page.matches("<time").count(), 2, "Milk has no date: {page}");
    // A dated todo's checkbox is described by its date (and "overdue").
    assert!(
        page.contains(r#"id="done-1" name="done" autocomplete="off" aria-describedby="due-1">"#),
        "{page}"
    );
    assert!(
        page.contains(r#"id="done-3" name="done" autocomplete="off">"#),
        "Milk's isn't: {page}"
    );

    // Done, it's no longer overdue.
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        page.contains(
            r#"<small id="due-1" data-due><time datetime="2001-01-02">2 Jan 2001</time></small>"#
        ),
        "{page}"
    );

    // A date that doesn't exist is refused, the due field marked, and the
    // draft kept.
    for htmx in [false, true] {
        let res = app
            .clone()
            .oneshot(post("/todos", "title=Eggs&due=2026-02-30", htmx)?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_string(res).await?;
        assert!(body.contains("Pick a date that exists."), "{body}");
        assert!(
            body.contains(
                r#"value="2026-02-30" autofocus aria-invalid="true" aria-describedby="due-error""#
            ),
            "{body}"
        );
        assert!(body.contains(r#"value="Eggs""#), "{body}");
        // Only the due field is marked: the title input's own attributes
        // carry no aria-invalid.
        let title_input = body
            .split(r#"<input id="title""#)
            .nth(1)
            .and_then(|rest| rest.split('>').next())
            .ok_or("no title input")?;
        assert!(!title_input.contains("aria-invalid"), "{title_input}");
        // The refused field takes the focus, not the title.
        assert!(!title_input.contains("autofocus"), "{title_input}");
    }
    assert_eq!(titles(&app).await?.len(), 3);
    Ok(())
}

#[tokio::test]
async fn todos_are_edited_on_their_own_page() -> TestResult {
    let app = test_app().await?;
    app.clone()
        .oneshot(post("/todos", "title=Milk&due=2099-10-01", false)?)
        .await?;
    // The row links to its edit page, which holds its title and date.
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"<a href="/todos/1/edit" aria-label="Edit: Milk">"#),
        "{list}"
    );
    let res = app.clone().oneshot(get("/todos/1/edit")?).await?;
    assert_eq!(res.status(), StatusCode::OK);
    let form = body_string(res).await?;
    assert!(
        form.contains("<title>Edit: Milk · Waymark</title>"),
        "{form}"
    );
    assert!(
        form.contains(r#"<form method="post" action="/todos/1/edit">"#),
        "{form}"
    );
    assert!(
        form.contains(r#"value="Milk" required list="suggestions" autofocus"#),
        "{form}"
    );
    assert!(form.contains(r#"type="date" value="2099-10-01""#), "{form}");

    // Saving changes both and returns to the list; an empty date clears it.
    let res = app
        .clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Oat+milk&due=2099-11-02",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        res.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
        Some("/todos")
    );
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"<label for="done-1">Oat milk</label>"#),
        "{list}"
    );
    assert!(list.contains(r#"datetime="2099-11-02""#), "{list}");
    app.clone()
        .oneshot(post("/todos/1/edit", "title=Oat+milk&due=", false)?)
        .await?;
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(!list.contains("<time"), "{list}");

    // A refusal re-renders the page with the field marked and focused.
    let res = app
        .clone()
        .oneshot(post("/todos/1/edit", "title=+&due=", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let form = body_string(res).await?;
    assert!(form.contains("Add a title."), "{form}");
    assert!(
        form.contains(r#"autofocus maxlength="200" autocomplete="off" aria-invalid="true""#),
        "{form}"
    );
    assert_eq!(titles(&app).await?, ["Oat milk"]);

    // A todo that's gone: a page saying so, for both the form and a save.
    let res = app.clone().oneshot(get("/todos/9/edit")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert!(body_string(res).await?.contains("That todo's gone."));
    let res = app
        .clone()
        .oneshot(post("/todos/9/edit", "title=Ghost", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn todos_have_sub_tasks_one_level_deep() -> TestResult {
    let app = groceries().await?;
    assert_eq!(
        titles(&app).await?,
        ["Pick up groceries", "Milk", "Bread", "Post the letter"]
    );

    // Collapsed under the parent with progress; open when asked.
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"<details id="subtasks-1"><summary aria-label="Sub-tasks: 0 of 2 done">0 of 2 done</summary>"#),
        "{list}"
    );
    assert!(
        list.contains(r#"aria-label="Delete: Pick up groceries and its 2 sub-tasks""#),
        "{list}"
    );
    // A sub-task's row answers with its parent; its handle is the
    // sub-list's, which is sortable within the todo.
    assert!(list.contains(r##"hx-post="/todos/2/done" hx-trigger="change" hx-sync="this:replace" hx-target="#todo-1""##), "{list}");
    assert_eq!(list.matches(r#"data-handle="list""#).count(), 2, "{list}");
    assert_eq!(list.matches(r#"data-handle="sub""#).count(), 2, "{list}");
    assert!(
        list.contains(r#"data-parent="1"><li id="todo-2""#),
        "{list}"
    );
    let list = body_string(app.clone().oneshot(get("/todos?open=1")?).await?).await?;
    assert!(list.contains(r#"<details id="subtasks-1" open>"#), "{list}");

    // Ticking a sub-task answers with its parent, open, counted; the
    // parent isn't ticked (or crossed out).
    let res = app
        .clone()
        .oneshot(post("/todos/2/done", "done=on", true)?)
        .await?;
    let item = body_string(res).await?;
    assert!(item.starts_with(r#"<li id="todo-1""#), "{item}");
    assert!(
        item.contains(r#"<details id="subtasks-1" open><summary aria-label="Sub-tasks: 1 of 2 done">1 of 2 done</summary>"#),
        "{item}"
    );
    assert!(
        item.contains(r#"<input type="checkbox" id="done-1" name="done" autocomplete="off">"#),
        "{item}"
    );

    // Moves stay among siblings: the sub-task among its own, the todo
    // past its neighbour, not into the sub-tasks.
    let res = app.clone().oneshot(post("/todos/3/up", "", true)?).await?;
    assert!(body_string(res).await?.starts_with(r#"<li id="todo-1""#));
    app.clone().oneshot(post("/todos/4/up", "", false)?).await?;
    assert_eq!(
        titles(&app).await?,
        ["Post the letter", "Pick up groceries", "Bread", "Milk"]
    );
    let res = app
        .clone()
        .oneshot(post("/todos/2/down", "", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/todos?open=1"[..])
    );
    assert_eq!(
        titles(&app).await?,
        ["Post the letter", "Pick up groceries", "Bread", "Milk"]
    );
    Ok(())
}

#[tokio::test]
async fn sub_tasks_drill_down_and_edit_with_their_parent() -> TestResult {
    let app = groceries().await?;
    // A sub-task's own, added on its edit page: the list goes one level
    // down from a todo, the deeper one counted on its parent's row, a link
    // to that one's edit page, which lists it.
    let res = app
        .clone()
        .oneshot(post("/todos/2/subtasks", "title=Oat&back=edit", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/todos/2/edit?adding=1"[..])
    );
    assert_eq!(titles(&app).await?.len(), 4, "not a row of the list");
    let list = body_string(app.clone().oneshot(get("/todos?open=1")?).await?).await?;
    assert!(
        list.contains(r#"<a href="/todos/2/edit" data-subcount aria-label="Sub-tasks of Milk: 0 of 1 done">0 of 1 done</a>"#),
        "{list}"
    );
    let res = app
        .clone()
        .oneshot(post("/todos/5/edit", "title=Oat&due=&place=", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/todos/2/edit"[..]),
        "a deeper one returns to its parent's page"
    );
    app.clone()
        .oneshot(post("/todos/5/delete", "", false)?)
        .await?;
    let res = app
        .clone()
        .oneshot(post("/todos/1/subtasks", "title=+", true)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let item = body_string(res).await?;
    assert!(
        item.contains(r#"<div id="subtask-1-error" role="alert">Add a title.</div>"#),
        "{item}"
    );
    assert!(
        item.contains(r#"autofocus aria-invalid="true" aria-describedby="subtask-1-error""#),
        "{item}"
    );

    // Edit pages: the parent's lists them; a sub-task's says whose it is.
    app.clone()
        .oneshot(post("/todos/2/done", "done=on", false)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(page.contains(r#"<h2 id="subtasks-heading">Sub-tasks</h2><ul><li><a href="/todos/2/edit"><s>Milk</s></a> (done)</li><li><a href="/todos/3/edit">Bread</a></li>"#), "{page}");
    let page = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(
        page.contains(r#"A sub-task of <a href="/todos/1/edit">Pick up groceries</a>"#),
        "{page}"
    );
    assert!(
        page.contains("None ticked: same as Pick up groceries (nowhere in particular)."),
        "{page}"
    );
    assert!(
        page.contains("subtasks-heading"),
        "a sub-task's own: {page}"
    );
    let res = app
        .clone()
        .oneshot(post("/todos/2/edit", "title=Oat+milk&due=&place=", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/todos?open=1"[..])
    );

    // Deleting the parent deletes its sub-tasks.
    app.clone()
        .oneshot(post("/todos/1/delete", "", false)?)
        .await?;
    assert_eq!(titles(&app).await?, ["Post the letter"]);
    Ok(())
}

#[tokio::test]
async fn sub_tasks_take_their_parents_date_and_place() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let tomorrow = today.next_day().ok_or("date")?;
    crate::testing::exec(
        &pool,
        "INSERT INTO places (user_id, name, lat, lon) VALUES (1, 'Tesco', 54.32, -2.74)",
    )
    .await?;
    crate::testing::exec(
        &pool,
        &format!("INSERT INTO todos (user_id, title, due, position) VALUES (1, 'Groceries', '{today}', 1);
                  INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1)"),
    )
    .await?;
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Milk").await?;
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Cake").await?;
    // Cake has a date of its own.
    crate::testing::exec(
        &pool,
        &format!("UPDATE todos SET due = '{tomorrow}' WHERE id = 3"),
    )
    .await?;

    // "Same as" names the parent's place; saving it keeps none of its own.
    let page = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(
        page.contains("None ticked: same as Groceries (Tesco)."),
        "{page}"
    );
    app.clone()
        .oneshot(post("/todos/2/edit", "title=Milk&due=&place=", false)?)
        .await?;
    // None of its own (and still there).
    let own = crate::testing::count(
        &pool,
        "SELECT COUNT(*) FROM todos WHERE id = 2 AND NOT EXISTS (SELECT 1 FROM todo_places WHERE todo_id = 2)",
    )
    .await?;
    assert_eq!(own, 1);
    // The places page lists it at the parent's place, labelled.
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(page.contains(">Milk (Groceries)</a>"), "{page}");

    // The calendar: Milk on the parent's day, after the parent (by date,
    // then list order, not by its own empty date), Cake on its own.
    let month = format!("{:04}-{:02}", today.year(), u8::from(today.month()));
    let page = body_string(
        app.clone()
            .oneshot(get(&format!("/calendar?month={month}"))?)
            .await?,
    )
    .await?;
    assert!(page.contains(">Milk (Groceries)</a>"), "{page}");
    let (parent, milk) = (
        page.find(">Groceries</a>"),
        page.find(">Milk (Groceries)</a>"),
    );
    assert!(parent.is_some() && parent < milk, "{page}");
    // The map: both at Tesco, Milk today, Cake tomorrow.
    let page = body_string(app.clone().oneshot(get("/map")?).await?).await?;
    assert!(
        page.contains(">Milk (Groceries)</a>") && !page.contains("Cake"),
        "{page}"
    );
    let page = body_string(
        app.clone()
            .oneshot(get(&format!("/map?day={tomorrow}"))?)
            .await?,
    )
    .await?;
    assert!(
        page.contains("<strong>Tesco</strong>") && page.contains(">Cake (Groceries)</a>"),
        "{page}"
    );
    assert!(!page.contains("Milk"), "{page}");
    // Moving the parent moves Milk with it.
    crate::testing::exec(
        &pool,
        &format!("UPDATE todos SET due = '{tomorrow}' WHERE id = 1"),
    )
    .await?;
    let page = body_string(app.oneshot(get(&format!("/map?day={tomorrow}"))?).await?).await?;
    assert!(page.contains(">Milk (Groceries)</a>"), "{page}");
    Ok(())
}

#[tokio::test]
async fn acting_on_a_sub_task_thats_gone_answers_with_the_list() -> TestResult {
    let app = groceries().await?;
    // Milk deleted elsewhere; its row's controls still aim at the parent.
    app.clone()
        .oneshot(post("/todos/2/delete", "", false)?)
        .await?;
    for (uri, form) in [
        ("/todos/2/done", "done=on"),
        ("/todos/2/up", ""),
        ("/todos/2/delete", ""),
    ] {
        let res = app.clone().oneshot(post(uri, form, true)?).await?;
        let retarget = res.headers().get("hx-retarget").map(HeaderValue::as_bytes);
        assert_eq!(retarget, Some(&b"#todos"[..]), "{uri}");
        assert!(
            body_string(res)
                .await?
                .starts_with(r#"<section id="todos">"#),
            "{uri}"
        );
    }
    // Dragging the todos keeps the sub-tasks in their order.
    app.clone()
        .oneshot(post("/todos/order", "order=4,1", false)?)
        .await?;
    assert_eq!(
        titles(&app).await?,
        ["Post the letter", "Pick up groceries", "Bread"]
    );
    // A bad or gone ?open is ignored.
    for uri in ["/todos?open=abc", "/todos?open=99"] {
        let res = app.clone().oneshot(get(uri)?).await?;
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        assert!(
            !body_string(res).await?.contains("subtasks-1\" open"),
            "{uri}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn sub_tasks_are_added_from_the_edit_page_one_after_another() -> TestResult {
    let app = groceries().await?;
    let res = app
        .clone()
        .oneshot(post("/todos/1/subtasks", "title=Jam&back=edit", false)?)
        .await?;
    let to = res.headers().get(LOCATION).map(HeaderValue::as_bytes);
    assert_eq!(to, Some(&b"/todos/1/edit?adding=1"[..]));
    // The cursor in the sub-task field, not the title.
    let page = body_string(app.clone().oneshot(get("/todos/1/edit?adding=1")?).await?).await?;
    assert!(page.contains(r#"autocomplete="off" autofocus>"#), "{page}");
    assert_eq!(page.matches("autofocus").count(), 1, "{page}");
    // Refused: the edit page again, the message at the field.
    let res = app
        .clone()
        .oneshot(post("/todos/1/subtasks", "title=+&back=edit", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body_string(res).await?;
    assert!(
        page.contains(r#"<div id="subtask-error" role="alert">Add a title.</div>"#),
        "{page}"
    );
    assert!(page.contains("<h1>Edit todo</h1>"), "{page}");
    Ok(())
}

#[tokio::test]
async fn sub_tasks_are_dragged_within_their_todo() -> TestResult {
    let app = groceries().await?;
    // htmx gets the todo's item, open.
    let res = app
        .clone()
        .oneshot(post("/todos/order", "order=3,2&parent=1", true)?)
        .await?;
    let item = body_string(res).await?;
    assert!(item.starts_with(r#"<li id="todo-1""#), "{item}");
    assert!(item.contains(r#"<details id="subtasks-1" open>"#), "{item}");
    assert_eq!(
        titles(&app).await?,
        ["Pick up groceries", "Bread", "Milk", "Post the letter"]
    );
    // Ids from another list are ignored either way: a todo among the
    // sub-tasks, a sub-task among the todos.
    app.clone()
        .oneshot(post("/todos/order", "order=4,2&parent=1", false)?)
        .await?;
    assert_eq!(
        titles(&app).await?,
        ["Pick up groceries", "Milk", "Bread", "Post the letter"]
    );
    let res = app
        .clone()
        .oneshot(post("/todos/order", "order=3,4", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/todos"[..])
    );
    assert_eq!(
        titles(&app).await?,
        ["Post the letter", "Pick up groceries", "Milk", "Bread"]
    );
    // A plain post about sub-tasks returns to their todo, open.
    let res = app
        .clone()
        .oneshot(post("/todos/order", "order=3&parent=1", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/todos?open=1"[..])
    );
    assert_eq!(
        titles(&app).await?,
        ["Post the letter", "Pick up groceries", "Bread", "Milk"]
    );
    Ok(())
}

#[tokio::test]
async fn only_a_todo_has_sub_tasks_to_order() -> TestResult {
    let app = groceries().await?;
    // A sub-task, a gone todo, or nonsense as the parent: nothing
    // changes, and htmx gets the list as it is.
    for parent in ["2", "99"] {
        let form = format!("order=3,2&parent={parent}");
        let res = app
            .clone()
            .oneshot(post("/todos/order", &form, true)?)
            .await?;
        let retarget = res.headers().get("hx-retarget").map(HeaderValue::as_bytes);
        assert_eq!(retarget, Some(&b"#todos"[..]), "{parent}");
        assert!(
            body_string(res)
                .await?
                .starts_with(r#"<section id="todos">"#),
            "{parent}"
        );
    }
    // Nonsense is the list's own order: these ids aren't the list's.
    app.clone()
        .oneshot(post("/todos/order", "order=3,2&parent=abc", true)?)
        .await?;
    assert_eq!(
        titles(&app).await?,
        ["Pick up groceries", "Milk", "Bread", "Post the letter"]
    );
    Ok(())
}

#[tokio::test]
async fn other_views_list_sub_tasks_after_their_todo() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today().to_string();
    for (title, due) in [
        ("Groceries", Some(today.as_str())),
        ("Post", Some(today.as_str())),
    ] {
        let due = due.map_or_else(|| "NULL".to_owned(), |d| format!("'{d}'"));
        crate::testing::exec(
            &pool,
            &format!("INSERT INTO todos (user_id, title, due, position) VALUES (1, '{title}', {due}, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos))"),
        )
        .await?;
    }
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Milk").await?;
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Bread").await?;
    // Post first, then the sub-tasks reordered: ranks 1 and 2 now
    // repeat across the two sets.
    app.clone()
        .oneshot(post("/todos/order", "order=2,1", false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/order", "order=4,3&parent=1", false)?)
        .await?;
    let date = crate::dates::today();
    let month = format!("{:04}-{:02}", date.year(), u8::from(date.month()));
    let page = body_string(
        app.clone()
            .oneshot(get(&format!("/calendar?month={month}"))?)
            .await?,
    )
    .await?;
    let at = |text: &str| page.find(text).ok_or_else(|| format!("{text} missing"));
    assert!(at(">Post</a>")? < at(">Groceries</a>")?, "{page}");
    assert!(
        at(">Groceries</a>")? < at(">Bread (Groceries)</a>")?,
        "{page}"
    );
    assert!(
        at(">Bread (Groceries)</a>")? < at(">Milk (Groceries)</a>")?,
        "{page}"
    );
    assert_eq!(titles(&app).await?, ["Post", "Groceries", "Bread", "Milk"]);
    Ok(())
}

#[tokio::test]
async fn titles_already_used_are_suggested() -> TestResult {
    let app = groceries().await?;
    // Every title still kept, done or open, is suggested (a deleted
    // one goes with its todo); "MILK" is Milk's latest spelling.
    app.clone()
        .oneshot(post("/todos/4/delete", "", false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/subtasks", "title=MILK", false)?)
        .await?;
    let list = body_string(app.clone().oneshot(get("/todos?open=1")?).await?).await?;
    assert!(list.contains(r#"<section id="todos"><datalist id="suggestions"><option value="MILK"></option><option value="Bread"></option><option value="Pick up groceries"></option></datalist>"#), "{list}");
    // The add fields name it: the new todo's, and a todo's sub-tasks'.
    assert!(
        list.contains(r#"id="title" name="title" value="" required list="suggestions""#),
        "{list}"
    );
    assert!(
        list.contains(r#"id="subtask-1" name="title" value="" required list="suggestions""#),
        "{list}"
    );
    // A row's answer brings it too, out of band, so a sub-task just
    // added is suggested at once.
    let res = app
        .clone()
        .oneshot(post("/todos/1/subtasks", "title=Oat+milk", true)?)
        .await?;
    let item = body_string(res).await?;
    assert!(
        item.contains(r#"<datalist id="suggestions" hx-swap-oob="true"><option value="Oat milk">"#),
        "{item}"
    );
    // As does the edit page, which has it too.
    let page = body_string(app.oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(
        page.contains(
            r#"<datalist id="suggestions"><option value="Oat milk"></option><option value="MILK">"#
        ),
        "{page}"
    );
    assert!(
        page.contains(r#"id="subtask" name="title" value="" required list="suggestions""#),
        "{page}"
    );
    Ok(())
}

#[tokio::test]
async fn repeating_todos_come_again_when_ticked() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let next_week = crate::dates::parse(&{
        let julian = today.to_julian_day().checked_add(7).ok_or("date")?;
        time::Date::from_julian_day(julian)?.to_string()
    })
    .ok_or("date")?;
    app.clone()
        .oneshot(post("/todos", &format!("title=Bins&due={today}"), false)?)
        .await?;
    let form =
        format!("title=Bins&due={today}&place=&repeat_from=due&repeat_every=1&repeat_unit=week");
    let res = app
        .clone()
        .oneshot(post("/todos/1/edit", &form, false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"<small id="repeat-1" data-repeat>↻ every week</small>"#),
        "{list}"
    );
    assert!(
        list.contains(r#"aria-describedby="due-1 repeat-1""#),
        "{list}"
    );

    // Ticked: the list again, the done one gone (history), the next a
    // week on.
    let res = app
        .clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    let list = body_string(res).await?;
    assert!(list.starts_with(r#"<section id="todos">"#), "{list}");
    // The cursor on the next one's checkbox; the ticked one (history) in
    // view above it, today, without a form of its own.
    assert!(
        list.contains(r#"id="done-2" name="done" autocomplete="off" autofocus"#),
        "{list}"
    );
    assert_eq!(titles(&app).await?, ["Bins", "Bins"]);
    assert!(list.contains(r#"<li id="todo-1" data-history>"#), "{list}");
    assert!(
        list.contains(&format!(r#"<time datetime="{next_week}">"#)),
        "{list}"
    );
    // A second tick of the same one makes no second copy.
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    let count: i64 = crate::testing::count(&pool, "SELECT COUNT(*) FROM todos").await?;
    assert_eq!(count, 2);
    // The next one's page: the rule, and when it was done before.
    let form = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(form.contains(r#"<option value="due" selected>"#), "{form}");
    assert!(
        form.contains(&format!(
            "<p data-history>Done before: {}</p>",
            crate::dates::label(today, today)
        )),
        "{form}"
    );

    // "Every" needs a date; a bad count is refused at its field.
    let res = app
        .clone()
        .oneshot(post(
            "/todos/2/edit",
            "title=Bins&due=&place=&repeat_from=due&repeat_every=1&repeat_unit=week",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_string(res)
            .await?
            .contains("Give it a date to repeat from.")
    );
    let form =
        format!("title=Bins&due={today}&place=&repeat_from=due&repeat_every=0&repeat_unit=week");
    let res = app
        .clone()
        .oneshot(post("/todos/2/edit", &form, false)?)
        .await?;
    let page = body_string(res).await?;
    assert!(
        page.contains(r#"<legend>Repeat</legend><div id="repeat_every-error" role="alert">"#),
        "{page}"
    );
    // The database refuses half a rule.
    let half =
        crate::testing::exec(&pool, "UPDATE todos SET repeat_from = NULL WHERE id = 2").await;
    assert!(half.is_err(), "{half:?}");
    Ok(())
}

#[tokio::test]
async fn after_done_repeats_carry_their_sub_tasks() -> TestResult {
    let app = groceries().await?;
    let today = crate::dates::today();
    let soon = time::Date::from_julian_day(today.to_julian_day().checked_add(3).ok_or("date")?)?;
    // Three days after done; one of its sub-tasks already ticked.
    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Pick+up+groceries&due=&place=&repeat_from=done&repeat_every=3&repeat_unit=day",
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/todos/2/done", "done=on", false)?)
        .await?;
    // Sub-tasks can't repeat themselves: no fieldset.
    let form = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(!form.contains("<legend>Repeat</legend>"), "{form}");
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", false)?)
        .await?;
    // The next: due in three days, its sub-tasks back, none ticked;
    // the done one is history (in view today, above its next) and its
    // sub-tasks with it (off the list).
    assert_eq!(
        titles(&app).await?,
        [
            "Pick up groceries",
            "Pick up groceries",
            "Milk",
            "Bread",
            "Post the letter"
        ]
    );
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(&format!(r#"<time datetime="{soon}">"#)),
        "{list}"
    );
    assert!(
        list.contains(r#"<summary aria-label="Sub-tasks: 0 of 2 done">"#),
        "{list}"
    );
    assert!(list.contains("↻ 3 days after done"), "{list}");
    Ok(())
}

#[tokio::test]
async fn history_stays_out_of_the_way() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    for title in ["X", "S", "Y"] {
        app.clone()
            .oneshot(post(
                "/todos",
                &format!("title={title}&due={today}"),
                false,
            )?)
            .await?;
    }
    let form =
        format!("title=S&due={today}&place=&repeat_from=due&repeat_every=1&repeat_unit=week");
    app.clone()
        .oneshot(post("/todos/2/edit", &form, false)?)
        .await?;
    app.clone()
        .oneshot(post("/todos/2/done", "done=on", false)?)
        .await?;
    // Ticked before today: history, off the list (today's stays in view,
    // `todays_ticked_copy_stays_on_the_list`).
    crate::testing::exec(&pool, "UPDATE todos SET done_on = done_on - 1 WHERE id = 2").await?;
    assert_eq!(titles(&app).await?, ["X", "S", "Y"]);
    // Moves skip the hidden history (it shares the new copy's place).
    app.clone()
        .oneshot(post("/todos/1/down", "", false)?)
        .await?;
    assert_eq!(titles(&app).await?, ["S", "X", "Y"]);
    app.clone()
        .oneshot(post("/todos/4/down", "", false)?)
        .await?;
    assert_eq!(titles(&app).await?, ["X", "S", "Y"]);

    // History can't be unticked, from a stale page or over SSH.
    app.clone()
        .oneshot(post("/todos/2/done", "", false)?)
        .await?;
    assert_eq!(titles(&app).await?, ["X", "S", "Y"]);
    let open: i64 = crate::testing::count(
        &pool,
        "SELECT COUNT(*) FROM todos WHERE series_id = 2 AND NOT done",
    )
    .await?;
    assert_eq!(open, 1);
    let refused = crate::todos::ssh::done(
        crate::testing::ssh(&pool, Some("ada")).await?,
        "2".to_owned(),
    )
    .await?;
    assert!(matches!(refused, sherwood::Outcome::Rejected(_)));

    // A repeating todo's sub-task left open stays with its history: off
    // the map and the calendar (whose history it still shows).
    crate::testing::exec(
        &pool,
        "INSERT INTO places (user_id, name, lat, lon) VALUES (1, 'Shop', 54.3, -2.7)",
    )
    .await?;
    crate::testing::exec(
        &pool,
        "UPDATE todos SET repeat_from = 'done', due = NULL WHERE id = 4;
         INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 4, 1)",
    )
    .await?;
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 4, "Milk").await?;
    // Dated today itself: on today's map and this month's calendar, but
    // for the filters.
    crate::testing::exec(
        &pool,
        &format!("UPDATE todos SET due = '{today}' WHERE id = 5"),
    )
    .await?;
    app.clone()
        .oneshot(post("/todos/4/done", "done=on", false)?)
        .await?;
    let map = body_string(app.clone().oneshot(get("/map")?).await?).await?;
    // (Milk is 5: X 1, S 2, Y 3, S's next 4, Milk 5, then their next 6
    // and 7.)
    assert!(!map.contains("/todos/5/edit"), "{map}");
    let month = format!("{:04}-{:02}", today.year(), u8::from(today.month()));
    let calendar = body_string(
        app.oneshot(get(&format!("/calendar?month={month}"))?)
            .await?,
    )
    .await?;
    assert!(
        calendar.contains("><s>S</s></a>") && !calendar.contains("/todos/5/edit"),
        "{calendar}"
    );
    Ok(())
}

#[tokio::test]
async fn the_calendar_shows_a_month_of_due_todos() -> TestResult {
    let app = test_app().await?;
    for form in [
        "title=Plant+bulbs&due=2099-10-05",
        "title=Clean+gutters&due=2099-10-20",
        "title=Rake+leaves&due=2099-11-01",
        "title=No+date&due=",
    ] {
        app.clone().oneshot(post("/todos", form, false)?).await?;
    }
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", false)?)
        .await?;
    let res = app.clone().oneshot(get("/calendar?month=2099-10")?).await?;
    assert_eq!(res.status(), StatusCode::OK);
    let page = body_string(res).await?;
    assert!(
        page.contains("<title>October 2099 · Waymark</title>"),
        "{page}"
    );
    assert!(page.contains("<caption>October 2099</caption>"), "{page}");
    // A month of five weeks, Monday first; October 2099 starts on a
    // Thursday, so three blank cells come first.
    assert!(
        page.contains(r#"<th scope="col">Mon</th><th scope="col">Tue</th>"#),
        "{page}"
    );
    assert!(
        page.contains(
            r#"<tbody><tr><td></td><td></td><td></td><td><time datetime="2099-10-01">1</time>"#
        ),
        "{page}"
    );
    // Each todo in its day, linking to its edit page; done ones marked.
    assert!(
        page.contains(r#"<time datetime="2099-10-05">5</time><ul><li><a href="/todos/1/edit" title="Plant bulbs"><s>Plant bulbs</s></a>"#),
        "{page}"
    );
    assert!(
        page.contains(r#"<a href="/todos/2/edit" title="Clean gutters">Clean gutters</a>"#),
        "{page}"
    );
    assert!(
        !page.contains("Rake leaves"),
        "November's isn't here: {page}"
    );
    assert!(!page.contains("No date"), "{page}");
    // The agenda: the days with todos.
    assert!(
        page.contains(r#"<time datetime="2099-10-20">Tue 20 Oct 2099</time>"#),
        "{page}"
    );
    // Month links either way, and back to this month.
    assert!(
        page.contains(r#"href="/calendar?month=2099-09" rel="prev"><span aria-hidden="true">← </span>September 2099"#),
        "{page}"
    );
    assert!(
        page.contains(r#"href="/calendar?month=2099-11" rel="next">November 2099<span aria-hidden="true"> →</span>"#),
        "{page}"
    );
    assert!(
        page.contains(r#"<a href="/calendar">This month</a>"#),
        "{page}"
    );
    assert!(
        !page.contains(r#"aria-current="date""#),
        "today isn't in 2099: {page}"
    );

    // The agenda is labelled by its heading, and its titles wrap, so
    // they carry no `title` (that's for the grid's cut-short ones).
    let agenda = page
        .split(r#"<section id="agenda""#)
        .nth(1)
        .ok_or("no agenda")?;
    assert!(
        agenda.starts_with(r#" aria-labelledby="agenda-month">"#),
        "{agenda}"
    );
    assert!(!agenda.contains("title="), "{agenda}");
    // No month before year 1.
    let first = body_string(app.clone().oneshot(get("/calendar?month=0001-01")?).await?).await?;
    assert!(!first.contains(r#"rel="prev""#), "{first}");
    assert!(first.contains(r#"rel="next""#), "{first}");

    // This month: today is marked, once in the grid; a nonsense month is
    // this month too.
    for uri in ["/calendar", "/calendar?month=soon"] {
        let page = body_string(app.clone().oneshot(get(uri)?).await?).await?;
        assert_eq!(
            page.matches(r#"<td aria-current="date">"#).count(),
            1,
            "{uri}"
        );
        assert!(!page.contains("This month</a>"), "{uri}");
    }
    Ok(())
}

#[tokio::test]
async fn a_missing_place_is_a_foreign_key_violation() -> crate::testing::TestResult {
    let pool = crate::testing::database().await?;
    super::insert(&pool, crate::testing::ADA, "Milk", None).await?;
    let Err(err) = super::update(
        &pool,
        crate::testing::ADA,
        1,
        "Milk",
        None,
        super::Where {
            places: vec![99],
            kinds: Vec::new(),
        },
        None,
        None,
        None,
        None,
    )
    .await
    else {
        return Err("a missing place was accepted".into());
    };
    assert!(crate::db::Refused::is_foreign_key_violation(&err), "{err}");
    Ok(())
}

#[test]
fn titles_are_trimmed_and_bounded() {
    assert_eq!(validate("  Milk  ").as_deref(), Ok("Milk"));
    assert!(validate("   ").is_err());
    assert!(validate(&"x".repeat(200)).is_ok());
    assert!(validate(&"x".repeat(201)).is_err());
    // Pasted tabs and newlines become spaces; other controls are refused.
    assert_eq!(
        validate("Milk\tand\n\n eggs").as_deref(),
        Ok("Milk and eggs")
    );
    assert!(validate("\u{1b}[31mMilk").is_err());
}

// The write lock is an account's: while ada's is held, bob's writes go
// ahead and hers wait. (Within the lock's own 5s: other tests' first and
// second accounts share these keys, so a busy run can queue on them.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_accounts_writes_dont_wait_on_anothers() -> TestResult {
    use crate::todos::insert;
    use std::time::Duration;
    let pool = crate::testing::database().await?;
    let bob = crate::testing::add_account(&pool, "bob").await?;
    let mut held = pool.begin().await?;
    crate::db::write_lock(&mut held, ADA).await?;

    tokio::time::timeout(Duration::from_secs(5), insert(&pool, bob, "Bread", None)).await??;
    let hers = tokio::spawn({
        let pool = pool.clone();
        async move { insert(&pool, ADA, "Milk", None).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!hers.is_finished(), "ada's write went ahead of her lock");
    held.commit().await?;
    tokio::time::timeout(Duration::from_secs(5), hers).await???;
    Ok(())
}

// Writes at once go one at a time (the write lock): adds take distinct
// positions, and moves from either side of a todo keep positions distinct...
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writes_at_once_go_one_at_a_time() -> TestResult {
    use crate::todos::{Direction, insert, insert_subtask, swap_with_neighbour};
    let pool = crate::testing::database().await?;
    let mut adds = tokio::task::JoinSet::new();
    for n in 0..20 {
        let pool = pool.clone();
        adds.spawn(
            async move { insert(&pool, crate::testing::ADA, &format!("Todo {n}"), None).await },
        );
    }
    while let Some(add) = adds.join_next().await {
        add??;
    }
    let positions =
        crate::testing::count(&pool, "SELECT COUNT(DISTINCT position) FROM todos").await?;
    assert_eq!(positions, 20);

    // Three sub-tasks: the top one down and the bottom one up at once both
    // swap with the middle one, which, from stale positions, ties two.
    for round in 0..10 {
        let parent = insert(
            &pool,
            crate::testing::ADA,
            &format!("Shopping {round}"),
            None,
        )
        .await?;
        let mut subs = Vec::new();
        for title in ["Milk", "Bread", "Eggs"] {
            subs.push(
                insert_subtask(&pool, crate::testing::ADA, parent, title)
                    .await?
                    .ok_or("no sub-task")?,
            );
        }
        let (Some(&top), Some(&bottom)) = (subs.first(), subs.last()) else {
            return Err("no sub-tasks".into());
        };
        let (down, up) = tokio::join!(
            swap_with_neighbour(&pool, crate::testing::ADA, top, Direction::Down),
            swap_with_neighbour(&pool, crate::testing::ADA, bottom, Direction::Up),
        );
        down?;
        up?;
        let positions = crate::testing::count(
            &pool,
            &format!("SELECT COUNT(DISTINCT position) FROM todos WHERE parent_id = {parent}"),
        )
        .await?;
        assert_eq!(positions, 3, "round {round}");
    }
    Ok(())
}

// ...and a tick racing an untick of a repeating todo leaves one open copy,
// a sub-task added as its todo goes is added first or refused, never an
// error, and deleting a todo while its sub-tasks are dragged doesn't
// deadlock (the cascade).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writes_at_once_go_one_at_a_time_through_rolls_and_deletes() -> TestResult {
    use crate::todos::{insert, insert_subtask, remove, set_done, set_order};
    let pool = crate::testing::database().await?;

    for round in 0..10 {
        let id = insert(
            &pool,
            crate::testing::ADA,
            &format!("Water plants {round}"),
            None,
        )
        .await?;
        crate::testing::exec(
            &pool,
            &format!(
                "UPDATE todos SET repeat_every = 1, repeat_unit = 'week', repeat_from = 'done'
                 WHERE id = {id}"
            ),
        )
        .await?;
        let (tick, untick) = tokio::join!(
            set_done(&pool, crate::testing::ADA, id, true),
            set_done(&pool, crate::testing::ADA, id, false)
        );
        tick?;
        untick?;
        let open = crate::testing::count(
            &pool,
            &format!(
                "SELECT COUNT(*) FROM todos WHERE (id = {id} OR series_id = {id}) AND NOT done"
            ),
        )
        .await?;
        assert_eq!(open, 1, "round {round}");
    }

    for round in 0..10 {
        let parent = insert(
            &pool,
            crate::testing::ADA,
            &format!("Groceries {round}"),
            None,
        )
        .await?;
        let (added, removed) = tokio::join!(
            insert_subtask(&pool, crate::testing::ADA, parent, "Milk"),
            remove(&pool, crate::testing::ADA, parent)
        );
        added?;
        removed?;
    }

    // A deadlock here is a matter of timing: without the lock, 200 rounds
    // hit one in most runs, not all.
    for round in 0..200 {
        let parent = insert(&pool, crate::testing::ADA, &format!("Chores {round}"), None).await?;
        let mut subs = Vec::new();
        for title in ["Sweep", "Dust", "Mop"] {
            subs.push(
                insert_subtask(&pool, crate::testing::ADA, parent, title)
                    .await?
                    .ok_or("no sub-task")?,
            );
        }
        subs.reverse();
        let (dragged, removed) = tokio::join!(
            set_order(&pool, crate::testing::ADA, Some(parent), &subs),
            remove(&pool, crate::testing::ADA, parent)
        );
        dragged?;
        removed?;
    }
    Ok(())
}

// Four levels, inserted directly (past adding's cap): a repeating top todo
// with a date, place and event; Mid; Low with its own date; Lower; then
// Next, a top-level todo.
async fn nested() -> Result<crate::db::Pool, BoxError> {
    let pool = crate::testing::database().await?;
    let today = crate::dates::today();
    crate::testing::exec(
        &pool,
        &format!(
            "INSERT INTO places (user_id, name) VALUES (1, 'Tesco');
             INSERT INTO events (user_id, title, starts) VALUES (1, 'Trip', '{today}');
             INSERT INTO todos (user_id, title, position, due, event_id,
                                repeat_every, repeat_unit, repeat_from)
                 VALUES (1, 'Top', 1, '{today}', 1, 1, 'week', 'due');
             INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1);
             INSERT INTO todos (user_id, title, position, parent_id) VALUES (1, 'Mid', 3, 1);
             INSERT INTO todos (user_id, title, position, parent_id, due)
                 VALUES (1, 'Low', 4, 2, '2099-01-01');
             INSERT INTO todos (user_id, title, position, parent_id) VALUES (1, 'Lower', 5, 3);
             INSERT INTO todos (user_id, title, position) VALUES (1, 'Next', 2);"
        ),
    )
    .await?;
    Ok(pool)
}

// Sub-tasks at any depth (the schema's; adding stops at `MAX_DEPTH`): each
// takes its date, place and event from its nearest ancestor with one (so
// all are on its place's page); lists go depth first.
#[tokio::test]
async fn sub_tasks_nest_to_any_depth() -> TestResult {
    let pool = nested().await?;
    let ada = crate::testing::ADA;
    let lower = super::find(&pool, ada, 4).await?.ok_or("Lower")?;
    assert_eq!(
        lower.effective_due,
        crate::dates::parse("2099-01-01"),
        "Low's, the nearest"
    );
    assert_eq!(lower.effective_place_ids, [1], "Top's, three up");
    assert_eq!(lower.parent_places, ["Tesco"], "its parent's, inherited");
    assert_eq!(lower.event.as_deref(), Some("Trip"));
    assert_eq!(lower.parent.as_deref(), Some("Low"));
    let titles = |todos: Vec<super::Todo>| todos.into_iter().map(|t| t.title).collect::<Vec<_>>();
    assert_eq!(
        titles(super::at_place(&pool, ada, 1).await?),
        ["Top", "Mid", "Low", "Lower"]
    );
    assert_eq!(
        titles(super::todos(&pool, ada).await?),
        ["Top", "Mid", "Low", "Lower", "Next"]
    );
    // Adding stops at the cap: under Lower (a fifth level), not under that.
    let lowest = super::insert_subtask(&pool, ada, 4, "Lowest")
        .await?
        .ok_or("Lowest")?;
    assert!(
        super::insert_subtask(&pool, ada, lowest, "Oat")
            .await?
            .is_none()
    );

    Ok(())
}

// A repeating todo's whole subtree comes again, each sub-task under its
// own parent's copy, and the old one's goes into history with it; nothing
// is added under history.
#[tokio::test]
async fn a_repeating_todos_whole_subtree_comes_again() -> TestResult {
    let pool = nested().await?;
    let ada = crate::testing::ADA;
    let titles = |todos: Vec<super::Todo>| todos.into_iter().map(|t| t.title).collect::<Vec<_>>();
    assert!(
        super::insert_subtask(&pool, ada, 1, "Bread")
            .await?
            .is_some()
    );
    super::set_done(&pool, ada, 1, true).await?;
    let current = titles(super::todos(&pool, ada).await?);
    assert_eq!(
        current,
        ["Top", "Mid", "Low", "Lower", "Bread", "Next"],
        "the copy's, not history's"
    );
    let copy = super::next_copy(&pool, ada, 1).await?.ok_or("copy")?;
    let copied = count(
        &pool,
        &format!(
            "SELECT COUNT(*) FROM todo_rows(1)
             WHERE list_path[2] = {copy} AND NOT done AND current"
        ),
    )
    .await?;
    assert_eq!(copied, 5, "the copy and its whole subtree");
    let history = count(
        &pool,
        "SELECT COUNT(*) FROM todo_rows(1) WHERE list_path[2] = 1 AND NOT current",
    )
    .await?;
    assert_eq!(history, 5, "history takes its subtree with it");
    // Each sub-task under its own parent's copy: the copy keeps the shape.
    let shape = count(
        &pool,
        &format!(
            "SELECT COUNT(*) FROM todo_rows(1) c JOIN todo_rows(1) p ON p.id = c.parent_id
             WHERE c.list_path[2] = {copy} AND c.depth = p.depth + 1
               AND (c.title, p.title) IN (('Mid', 'Top'), ('Low', 'Mid'), ('Lower', 'Low'), ('Bread', 'Top'))"
        ),
    )
    .await?;
    assert_eq!(shape, 4, "the copy keeps its tree's shape");
    // Nothing goes under history (the web as SSH).
    assert!(
        super::insert_subtask(&pool, ada, 1, "Late")
            .await?
            .is_none()
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM todos WHERE title = 'Lower' AND parent_id IS NOT NULL"
        )
        .await?,
        2
    );
    Ok(())
}

// A checklist (a place's page) nests every level under its parent; the
// deepest level's edit page says it can't have sub-tasks, and lists none.
#[tokio::test]
async fn checklists_nest_every_level() -> TestResult {
    let pool = nested().await?;
    let lowest = super::insert_subtask(&pool, crate::testing::ADA, 4, "Lowest")
        .await?
        .ok_or("Lowest")?;
    let app = app_on(pool).await?;
    let page = body_string(app.clone().oneshot(get("/places/1")?).await?).await?;
    let here = page
        .split(r#"<section id="here""#)
        .nth(1)
        .unwrap_or_default();
    assert_eq!(here.matches("<ul>").count(), 5, "a list a level: {here}");
    assert!(
        here.contains(">Lowest</label>"),
        "under its parent, unlabelled: {here}"
    );
    let page = body_string(app.oneshot(get(&format!("/todos/{lowest}/edit"))?).await?).await?;
    assert!(
        page.contains("Sub-tasks go 5 levels deep, so this one can&#39;t have its own.")
            || page.contains("Sub-tasks go 5 levels deep, so this one can't have its own."),
        "{page}"
    );
    assert!(!page.contains("subtasks-heading"), "{page}");
    Ok(())
}

// Deleting says how many go with it (every level); an htmx answer keeps a
// sub-task's count of its own; done ones sink at every level of a
// checklist; at the deepest level, an add from the edit page goes back
// there, whatever the title.
#[tokio::test]
async fn deep_sub_tasks_on_the_list_and_checklists() -> TestResult {
    let pool = nested().await?;
    let ada = crate::testing::ADA;
    let lowest = super::insert_subtask(&pool, ada, 4, "Lowest")
        .await?
        .ok_or("Lowest")?;
    super::set_done(&pool, ada, lowest, true).await?;
    super::insert_subtask(&pool, ada, 4, "Later")
        .await?
        .ok_or("Later")?;
    let app = app_on(pool).await?;
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"aria-label="Delete: Top and its 5 sub-tasks""#),
        "{list}"
    );

    let item = body_string(
        app.clone()
            .oneshot(post("/todos/2/done", "done=on", true)?)
            .await?,
    )
    .await?;
    assert!(
        item.contains(r#"<a href="/todos/2/edit" data-subcount"#),
        "{item}"
    );

    let page = body_string(app.clone().oneshot(get("/places/1")?).await?).await?;
    let (later, lowest_at) = (
        page.find(">Later</label>"),
        page.find("><s>Lowest</s></label>"),
    );
    assert!(
        later.is_some() && later < lowest_at,
        "open before done, five levels down: {page}"
    );

    // A title it would refuse too: the depth is checked first.
    for title in ["Flour", ""] {
        let res = app
            .clone()
            .oneshot(post(
                &format!("/todos/{lowest}/subtasks"),
                &format!("title={title}&back=edit"),
                false,
            )?)
            .await?;
        assert_eq!(
            res.headers().get(LOCATION).and_then(|v| v.to_str().ok()),
            Some(format!("/todos/{lowest}/edit").as_str()),
            "{title}"
        );
    }
    Ok(())
}

// A ticked sub-task is struck; its parent, answering for it, isn't.
#[tokio::test]
async fn a_ticked_sub_task_leaves_its_parent_unstruck() -> TestResult {
    let app = groceries().await?;
    let item = body_string(app.oneshot(post("/todos/2/done", "done=on", true)?).await?).await?;
    assert!(
        item.contains(r#"<label for="done-2"><s>Milk</s></label>"#),
        "{item}"
    );
    assert!(
        item.contains(r#"<label for="done-1">Pick up groceries</label>"#),
        "{item}"
    );
    Ok(())
}

// A "where" said: places, then kinds as "any …", the last after "or".
#[test]
fn a_where_reads_as_alternatives() {
    let names = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    assert_eq!(super::where_label(&[], &[]), None);
    assert_eq!(
        super::where_label(&names(&["Tesco"]), &[]).as_deref(),
        Some("Tesco")
    );
    assert_eq!(
        super::where_label(&names(&["Boots", "Tesco"]), &names(&["pharmacy"])).as_deref(),
        Some("Boots, Tesco or any pharmacy")
    );
}

// The pool's connections run without JIT (`db::connect_with`), which
// `todo_rows` would otherwise trip from about a thousand todos.
#[tokio::test]
async fn the_pool_runs_without_jit() -> TestResult {
    let pool = crate::testing::database().await?;
    let jit: String = sqlx::query_scalar("SELECT current_setting('jit')")
        .fetch_one(&pool)
        .await?;
    assert_eq!(jit, "off");
    Ok(())
}

// History is one rule: `todo_rows` applies `is_history`'s to every row at
// once (a join, not a call per row), and the two agree on every todo,
// history and not (a series ticked twice: two done copies, one open).
#[tokio::test]
async fn history_is_one_rule() -> TestResult {
    let pool = nested().await?;
    let ada = crate::testing::ADA;
    super::set_done(&pool, ada, 1, true).await?;
    let copy = super::next_copy(&pool, ada, 1).await?.ok_or("copy")?;
    super::set_done(&pool, ada, copy, true).await?;
    let history = count(&pool, "SELECT COUNT(*) FROM todos t WHERE is_history(t)").await?;
    assert_eq!(history, 2, "both done copies");
    let disagree = count(
        &pool,
        "SELECT COUNT(*) FROM todo_rows(1) r JOIN todos t ON t.id = r.id
         WHERE r.current <> (NOT is_history(t) AND NOT r.under_history)",
    )
    .await?;
    assert_eq!(disagree, 0);
    // And on rows no write makes: an old copy open again, the newest done.
    crate::testing::exec(
        &pool,
        "UPDATE todos SET done = NOT done
         WHERE id = 1 OR id = (SELECT MAX(id) FROM todos WHERE series_id = 1)",
    )
    .await?;
    let disagree = count(
        &pool,
        "SELECT COUNT(*) FROM todo_rows(1) r JOIN todos t ON t.id = r.id
         WHERE r.current <> (NOT is_history(t) AND NOT r.under_history)",
    )
    .await?;
    assert_eq!(disagree, 0, "on any row");
    Ok(())
}

// The list keeps today's ticks in view, a repeating todo's ticked copy
// (history) beside its next: drawn ticked and struck, with nothing to do
// and no id for a drag; yesterday's copy off the list.
#[tokio::test]
async fn todays_ticked_copy_stays_on_the_list() -> TestResult {
    let pool = crate::testing::database().await?;
    let app = app_on(pool.clone()).await?;
    for title in ["Read", "Old"] {
        super::insert(&pool, crate::testing::ADA, title, None).await?;
    }
    crate::testing::exec(
        &pool,
        "UPDATE todos SET repeat_every = 1, repeat_unit = 'day', repeat_from = 'done'",
    )
    .await?;
    for id in [1, 2] {
        super::set_done(&pool, crate::testing::ADA, id, true).await?;
    }
    crate::testing::exec(&pool, "UPDATE todos SET done_on = done_on - 1 WHERE id = 2").await?;
    let list = body_string(app.oneshot(get("/todos")?).await?).await?;
    let row = list.split(r#"<li id="todo-1""#).nth(1).unwrap_or_default();
    let row = row.split("</li>").next().unwrap_or_default();
    assert!(row.starts_with(" data-history>"), "no data-id: {row}");
    assert!(
        row.contains("checked disabled") && row.contains("<s>Read</s>"),
        "{row}"
    );
    assert!(
        !row.contains("<form") && !row.contains("data-handle"),
        "{row}"
    );
    assert!(
        list.find(r#"<li id="todo-1""#) < list.find(r#"<li id="todo-3""#),
        "beside its next: {list}"
    );
    assert!(!list.contains(r#"<li id="todo-2""#), "yesterday's: {list}");
    Ok(())
}

// A todo's amount: a cost reads plain, income marked; the form shows it
// back; a bad amount is refused at its field; empty is none; another
// currency reads in its own symbol and places.
#[tokio::test]
async fn todos_carry_an_amount() -> TestResult {
    let pool = crate::testing::database().await?;
    let app = app_on(pool.clone()).await?;
    let save = |id: i64, form: &str| {
        let (app, form) = (app.clone(), form.to_owned());
        async move {
            Ok::<_, BoxError>(
                app.oneshot(post(&format!("/todos/{id}/edit"), &form, false)?)
                    .await?,
            )
        }
    };
    let page = |uri: &str| {
        let (app, uri) = (app.clone(), uri.to_owned());
        async move { body_string(app.oneshot(get(&uri)?).await?).await }
    };
    super::insert(&pool, crate::testing::ADA, "Rent", None).await?;
    let res = save(1, "title=Rent&due=&amount=850&direction=cost").await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let list = page("/todos").await?;
    assert!(
        list.contains(r#"<small id="amount-1" data-amount>£850.00</small>"#),
        "{list}"
    );
    assert!(list.contains(r#"aria-describedby="amount-1""#), "{list}");
    let form = page("/todos/1/edit").await?;
    assert!(form.contains(r#"name="amount" value="850.00""#), "{form}");
    assert!(form.contains(r#"value="cost" checked"#), "{form}");

    save(1, "title=Rent&due=&amount=20.5&direction=income").await?;
    let list = page("/todos").await?;
    assert!(list.contains(">+£20.50</small>"), "income marked: {list}");
    // Shown back as income, so saving again keeps it income.
    let form = page("/todos/1/edit").await?;
    assert!(form.contains(r#"name="amount" value="20.50""#), "{form}");
    assert!(form.contains(r#"value="income" checked"#), "{form}");

    // Refused at its field, the message in its fieldset, the draft kept.
    let res = save(1, "title=Rent&due=&amount=12.345&direction=income").await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let form = body_string(res).await?;
    assert!(
        form.contains(r#"id="amount" name="amount" value="12.345""#),
        "{form}"
    );
    assert!(
        form.contains(r#"autofocus aria-invalid="true" aria-describedby="amount-error""#),
        "{form}"
    );
    assert!(
        form.contains(r#"value="income" checked"#),
        "the draft kept: {form}"
    );
    assert_eq!(
        form.matches(r#"id="amount-error""#).count(),
        1,
        "said once, not at the top too: {form}"
    );
    let fieldset = form
        .split("<legend>Amount (optional)</legend>")
        .nth(1)
        .unwrap_or_default();
    assert!(
        fieldset.starts_with(r#"<div id="amount-error" role="alert">"#),
        "at its field: {form}"
    );
    save(1, "title=Rent&due=&amount=&direction=cost").await?;
    let none = "SELECT COUNT(*) FROM todos WHERE id = 1 AND amount IS NULL";
    assert_eq!(count(&pool, none).await?, 1, "empty is none");

    // The account's currency: yen, whole units.
    crate::testing::exec(
        &pool,
        "UPDATE todos SET amount = -15000 WHERE id = 1;
         UPDATE users SET currency = 'JPY' WHERE id = 1;",
    )
    .await?;
    let list = page("/todos").await?;
    assert!(
        list.contains(r#"<small id="amount-1" data-amount>¥15,000</small>"#),
        "{list}"
    );
    Ok(())
}

// Amounts beyond a row: a parent's open sub-tasks' total (every level,
// costs and income apart); a repeating bill's next copy, and its
// sub-task's, keep theirs; the board, the calendar, a place's checklist and
// an event's page say them.
#[tokio::test]
async fn amounts_total_carry_and_show_everywhere() -> TestResult {
    let pool = crate::testing::database().await?;
    let app = app_on(pool.clone()).await?;
    let save = |id: i64, form: &str| {
        let (app, form) = (app.clone(), form.to_owned());
        async move {
            Ok::<_, BoxError>(
                app.oneshot(post(&format!("/todos/{id}/edit"), &form, false)?)
                    .await?,
            )
        }
    };
    let page = |uri: &str| {
        let (app, uri) = (app.clone(), uri.to_owned());
        async move { body_string(app.oneshot(get(&uri)?).await?).await }
    };
    // Rent (1) as in the test above, so the ids match its fixtures.
    super::insert(&pool, crate::testing::ADA, "Rent", None).await?;
    // Groceries: Milk £1.20 (open), Bread £2.30 (done), under Milk a
    // refund of £5.00, and under Bread crumbs at £0.50, still open: every
    // open sub-task below, at all levels (a done one's open ones too),
    // costs and income apart.
    super::insert(&pool, crate::testing::ADA, "Groceries", None).await?;
    for (parent, title, amount) in [
        (2, "Milk", -120),
        (2, "Bread", -230),
        (3, "Refund", 500),
        (4, "Crumbs", -50),
    ] {
        let id = super::insert_subtask(&pool, crate::testing::ADA, parent, title)
            .await?
            .ok_or("sub-task")?;
        crate::testing::exec(
            &pool,
            &format!("UPDATE todos SET amount = {amount} WHERE id = {id}"),
        )
        .await?;
    }
    crate::testing::exec(&pool, "UPDATE todos SET done = true WHERE title = 'Bread'").await?;
    let list = page("/todos").await?;
    assert!(
        list.contains("<small data-subtotal>sub-tasks £1.70 · +£5.00</small>"),
        "{list}"
    );
    let board = page("/board").await?;
    assert!(
        board.contains("<small data-subtotal>sub-tasks £1.70 · +£5.00</small>"),
        "the board's too: {board}"
    );

    // A monthly bill comes again with its amount, and its sub-task's.
    let tax = super::insert(&pool, crate::testing::ADA, "Council tax", None).await?;
    let today = crate::dates::today();
    save(tax, &format!("title=Council+tax&due={today}&amount=150&direction=cost&repeat_from=due&repeat_every=1&repeat_unit=month")).await?;
    let fee = super::insert_subtask(&pool, crate::testing::ADA, tax, "Fee")
        .await?
        .ok_or("fee")?;
    crate::testing::exec(
        &pool,
        &format!("UPDATE todos SET amount = -250 WHERE id = {fee}"),
    )
    .await?;
    super::set_done(&pool, crate::testing::ADA, tax, true).await?;
    let next = super::next_copy(&pool, crate::testing::ADA, tax)
        .await?
        .ok_or("next")?;
    let kept = format!("SELECT COUNT(*) FROM todos WHERE id = {next} AND amount = -15000");
    assert_eq!(count(&pool, &kept).await?, 1);
    let fee_kept = format!(
        "SELECT COUNT(*) FROM todos WHERE parent_id = {next} AND title = 'Fee' AND amount = -250"
    );
    assert_eq!(count(&pool, &fee_kept).await?, 1, "its sub-task's too");

    // The other views: the board, the calendar (this month's: the ticked
    // bill), a place's checklist (Groceries there, Milk with it), an
    // event's page.
    let board = page("/board").await?;
    assert!(
        board.contains("<small data-amount>£150.00</small>"),
        "{board}"
    );
    let calendar = page("/calendar").await?;
    assert!(
        calendar.contains("<small data-amount>£150.00</small>"),
        "{calendar}"
    );
    crate::testing::exec(
        &pool,
        &format!(
            "INSERT INTO places (user_id, name) VALUES (1, 'Tesco');
             INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 2, 1);
             INSERT INTO events (user_id, title, starts) VALUES (1, 'Move', '{today}');
             UPDATE todos SET event_id = 1 WHERE id = {next};"
        ),
    )
    .await?;
    let place = page("/places/1").await?;
    assert!(
        place.contains("<small data-amount>£1.20</small>"),
        "{place}"
    );
    let event = page("/events/1").await?;
    assert!(
        event.contains("<small data-amount>£150.00</small>"),
        "{event}"
    );

    Ok(())
}

// Ticked late, "every…" owes each slot: rent due two weeks ago, weekly,
// comes again a week after its own date (overdue too), none missing;
// "skipping missed ones" comes again after today. The edit page offers
// both, and says which a todo has.
#[tokio::test]
async fn every_owes_each_slot_unless_skipping() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let days = |n: i64| -> Result<time::Date, BoxError> {
        Ok(today.checked_add(time::Duration::days(n)).ok_or("date")?)
    };
    let late = days(-14)?;
    let mut ids = Vec::new();
    for (title, from) in [("Rent", "due"), ("Bins", "skip")] {
        let id = super::insert(&pool, crate::testing::ADA, title, None).await?;
        ids.push(id);
        let form = format!(
            "title={title}&due={late}&place=&repeat_from={from}&repeat_every=1&repeat_unit=week"
        );
        let res = app
            .clone()
            .oneshot(post(&format!("/todos/{id}/edit"), &form, false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        super::set_done(&pool, crate::testing::ADA, id, true).await?;
    }
    let due = |id| {
        let pool = pool.clone();
        async move {
            let next = super::next_copy(&pool, crate::testing::ADA, id)
                .await?
                .ok_or("next copy")?;
            crate::testing::count(
                &pool,
                &format!("SELECT (due - DATE '{today}')::bigint FROM todos WHERE id = {next}"),
            )
            .await
        }
    };
    let [rent, bins] = ids[..] else {
        return Err("two todos".into());
    };
    assert_eq!(due(rent).await?, -7, "a week after its own date");
    assert!(due(bins).await? > 0, "after today");
    let edit = body_string(
        app.clone()
            .oneshot(get(&format!("/todos/{bins}/edit"))?)
            .await?,
    )
    .await?;
    assert!(edit.contains(r#"<option value="skip" selected>"#), "{edit}");
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(list.contains("↻ every week, missed ones skipped"), "{list}");
    Ok(())
}

// Projected: a monthly rent shows on the calendar's months to come, quiet
// ("Expected", ↻), with its amount and a link to its open copy, never
// where a real copy is; ticked, the copy made is real and projections
// start after it. "After done" and sub-tasks aren't projected.
#[tokio::test]
async fn the_calendar_projects_repeats() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let this = today.replace_day(1)?;
    let month = |n: i64| -> Result<time::Date, BoxError> {
        let mut first = this;
        for _ in 0..n {
            first = first
                .checked_add(time::Duration::days(40))
                .ok_or("date")?
                .replace_day(1)?;
        }
        Ok(first)
    };
    let expected = |uri: String| {
        let app = app.clone();
        async move {
            let page = body_string(app.oneshot(get(&uri)?).await?).await?;
            // The grid's lists (the agenda repeats them).
            let grid = page
                .split(r#"<section id="agenda""#)
                .next()
                .unwrap_or_default();
            let lists: Vec<String> = grid
                .split(r#"<ul aria-label="Expected" data-projected>"#)
                .skip(1)
                .filter_map(|rest| rest.split("</ul>").next().map(str::to_owned))
                .collect();
            Ok::<_, BoxError>(lists)
        }
    };
    let at = |n: i64| -> Result<String, BoxError> {
        let first = month(n)?;
        Ok(format!(
            "/calendar?month={}-{:02}",
            first.year(),
            u8::from(first.month())
        ))
    };
    exec(
        &pool,
        &format!(
            "INSERT INTO todos (user_id, title, position, due, repeat_every, repeat_unit, repeat_from, amount)
             VALUES (1, 'Rent', 1, '{this}', 1, 'month', 'due', -85000),
                    (1, 'Water plants', 2, '{today}', 1, 'week', 'done', NULL);
             -- A sub-task never repeats on its own (the edit page gives it
             -- no rule); one that somehow had one isn't projected either.
             INSERT INTO todos (user_id, title, position, parent_id, due, repeat_every, repeat_unit, repeat_from)
             VALUES (1, 'Transfer', 1, 1, '{this}', 1, 'month', 'due');"
        ),
    )
    .await?;
    assert!(
        expected(at(0)?).await?.is_empty(),
        "its own month has the real one"
    );
    let next = expected(at(1)?).await?;
    assert_eq!(
        next,
        [
            r#"<li><a href="/todos/1/edit" title="Rent"><span aria-hidden="true">↻ </span><span class="visually-hidden">Expected: </span>Rent</a> <small data-amount>£850.00</small></li>"#
        ],
        "the 1st of next month"
    );
    assert_eq!(expected(at(2)?).await?.len(), 1, "and the month after");
    // The agenda (phones) lists the day too.
    let page = body_string(app.clone().oneshot(get(&at(1)?)?).await?).await?;
    let agenda = page
        .split(r#"<section id="agenda""#)
        .nth(1)
        .unwrap_or_default();
    assert!(
        agenda.contains(r#"<ul aria-label="Expected" data-projected>"#),
        "{agenda}"
    );

    // Ticked: next month's copy is real, so only the month after projects.
    super::set_done(&pool, crate::testing::ADA, 1, true).await?;
    assert!(expected(at(1)?).await?.is_empty());
    let later = expected(at(2)?).await?;
    let copy = super::next_copy(&pool, crate::testing::ADA, 1)
        .await?
        .ok_or("copy")?;
    assert!(
        later
            .first()
            .is_some_and(|li| li.contains(&format!(r#"href="/todos/{copy}/edit""#))),
        "{later:?}"
    );
    Ok(())
}

// A first copy never ticked keeps its series' day through a clamp (the
// 31st: 28 Feb, then 30 Apr, as ticking each would make); a skipping one
// starts after today; another account's never show.
#[tokio::test]
async fn projections_keep_the_series_day_and_the_account() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let bob = crate::testing::add_account(&pool, "bob").await?;
    let next = crate::dates::today()
        .replace_day(1)?
        .checked_add(time::Duration::days(40))
        .ok_or("date")?;
    exec(
        &pool,
        &format!(
            "INSERT INTO todos (user_id, title, position, due, repeat_every, repeat_unit, repeat_from)
             VALUES (1, 'Savings', 1, '2026-01-31', 1, 'month', 'due'),
                    (1, 'Bins', 2, '2026-01-15', 1, 'month', 'skip'),
                    ({}, 'Bobs rent', 1, '2026-01-31', 1, 'month', 'due')",
            bob.id()
        ),
    )
    .await?;
    let page = |month: String| {
        let app = app.clone();
        async move {
            body_string(
                app.oneshot(get(&format!("/calendar?month={month}"))?)
                    .await?,
            )
            .await
        }
    };
    let april = page("2026-04".to_owned()).await?;
    let grid = april
        .split(r#"<section id="agenda""#)
        .next()
        .unwrap_or_default();
    assert!(
        grid.contains(
            r#"<time datetime="2026-04-30">30</time><ul aria-label="Expected" data-projected>"#
        ),
        "{grid}"
    );
    assert!(
        !april.contains("Bins"),
        "skipped months aren't owed: {april}"
    );
    let later = page(format!("{}-{:02}", next.year(), u8::from(next.month()))).await?;
    assert!(later.contains("Expected: </span>Bins"), "{later}");
    assert!(!later.contains("Bobs rent") && !april.contains("Bobs rent"));
    Ok(())
}

// Over SSH, this month's agenda says what's expected, dimmed, unnumbered.
#[tokio::test]
async fn the_terminal_calendar_projects_repeats() -> TestResult {
    let pool = database().await?;
    let today = crate::dates::today();
    let this = today.replace_day(1)?;
    // Owed daily since before the month: every day of it expected.
    let due = this.checked_sub(time::Duration::days(10)).ok_or("date")?;
    exec(
        &pool,
        &format!(
            "INSERT INTO todos (user_id, title, position, due, repeat_every, repeat_unit, repeat_from, amount)
             VALUES (1, 'Pills', 1, '{due}', 1, 'day', 'due', -120)"
        ),
    )
    .await?;
    let text = crate::calendar::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
    let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
    let days = this.month().length(this.year());
    assert_eq!(
        lines.iter().filter(|l| *l == "  ↻ Pills · £1.20").count(),
        usize::from(days),
        "{lines:?}"
    );
    Ok(())
}

// A start: not to do before it. Saved on the edit page (never after its
// due date; alone is fine); the list keeps one not yet started in a
// closed "Not yet (N)" at the end, its row saying "from …" (describing
// its checkbox), still ticked and edited there; a sub-task waits with its
// todo; ↑/↓ stay on one side; a repeating one's next copy keeps its gap;
// started (today, or done), it's back in the list.
#[tokio::test]
async fn a_todo_waits_until_it_starts() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let days = |n: i64| -> Result<time::Date, BoxError> {
        Ok(today.checked_add(time::Duration::days(n)).ok_or("date")?)
    };
    let (starts, due) = (days(5)?, days(10)?);
    let save = |id: i64, form: String| {
        let app = app.clone();
        async move {
            Ok::<_, BoxError>(
                app.oneshot(post(&format!("/todos/{id}/edit"), &form, false)?)
                    .await?,
            )
        }
    };
    let list = || {
        let app = app.clone();
        async move { body_string(app.oneshot(get("/todos")?).await?).await }
    };
    super::insert(&pool, crate::testing::ADA, "Rent", None).await?;
    super::insert(&pool, crate::testing::ADA, "Milk", None).await?;
    let res = save(
        1,
        format!(
            "title=Rent&due={due}&starts={starts}&repeat_from=due&repeat_every=1&repeat_unit=month"
        ),
    )
    .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    super::insert_subtask(&pool, crate::testing::ADA, 1, "Transfer")
        .await?
        .ok_or("sub-task")?;

    let page = list().await?;
    let (now, later) = page
        .split_once(r#"<details id="not-yet">"#)
        .ok_or("no Not yet")?;
    assert!(
        now.contains(r#"<li id="todo-2""#) && !now.contains(r#"<li id="todo-1""#),
        "{now}"
    );
    assert!(
        later.starts_with("<summary>Not yet (1)</summary>"),
        "{later}"
    );
    assert!(
        later.contains("Transfer"),
        "its sub-task waits with it: {later}"
    );
    let label = crate::dates::label(starts, today);
    assert!(
        later.contains(&format!(
            r#"<small id="starts-1" data-starts>from <time datetime="{starts}">{label}</time>, due</small>"#
        )),
        "{later}"
    );
    assert!(
        later.contains(r#"aria-describedby="starts-1 due-1 repeat-1""#),
        "{later}"
    );
    let todos = super::todos(&pool, crate::testing::ADA).await?;
    let transfer = todos
        .iter()
        .find(|t| t.title == "Transfer")
        .ok_or("transfer")?;
    assert_eq!(transfer.effective_starts, Some(starts), "inherited");

    let res = save(2, format!("title=Milk&starts={today}")).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let page = list().await?;
    assert!(
        !page.contains(r#"id="starts-2""#),
        "started today: no label"
    );

    // ↑ from Milk: Rent, above it, waits apart, so nothing moves.
    app.clone().oneshot(post("/todos/2/up", "", false)?).await?;
    assert_eq!(
        count(&pool, "SELECT position FROM todos WHERE id = 2").await?,
        2,
        "not swapped with one not yet started"
    );

    // Ticked early: done, so back in the list; the next copy keeps its gap.
    super::set_done(&pool, crate::testing::ADA, 1, true).await?;
    let copy = super::next_copy(&pool, crate::testing::ADA, 1)
        .await?
        .ok_or("copy")?;
    assert_eq!(
        count(
            &pool,
            &format!("SELECT (due - starts)::bigint FROM todos WHERE id = {copy}")
        )
        .await?,
        5
    );
    let page = list().await?;
    let now = page
        .split(r#"<details id="not-yet">"#)
        .next()
        .unwrap_or_default();
    assert!(now.contains(r#"<li id="todo-1""#), "the done one: {now}");
    Ok(())
}

// A start after its due date, or not a date, is refused at its field; a
// start alone is fine.
#[tokio::test]
async fn a_start_is_checked() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let days = |n: i64| -> Result<time::Date, BoxError> {
        Ok(today.checked_add(time::Duration::days(n)).ok_or("date")?)
    };
    let (starts, due) = (days(5)?, days(10)?);
    let save = |id: i64, form: String| {
        let app = app.clone();
        async move {
            Ok::<_, BoxError>(
                app.oneshot(post(&format!("/todos/{id}/edit"), &form, false)?)
                    .await?,
            )
        }
    };
    super::insert(&pool, crate::testing::ADA, "Rent", None).await?;
    super::insert(&pool, crate::testing::ADA, "Milk", None).await?;
    // Refused: after its due date, or not a date; a start alone is fine.
    let res = save(2, format!("title=Milk&due={starts}&starts={due}")).await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused = body_string(res).await?;
    assert!(
        refused.contains(
            r#"<div id="starts-error" role="alert">Start it on or before its due date.</div>"#
        ),
        "{refused}"
    );
    assert!(
        refused.contains(r#"id="starts" name="starts" type="date""#)
            && refused.contains(r#"aria-invalid="true" aria-describedby="starts-error""#),
        "{refused}"
    );
    let res = save(2, "title=Milk&starts=2027-02-30".to_owned()).await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let res = save(2, format!("title=Milk&starts={starts}")).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let form = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(
        form.contains(&format!(r#"name="starts" type="date" value="{starts}""#)),
        "shown back: {form}"
    );
    Ok(())
}

// Start dates' edges: a start on its due date is fine; ticked early, a
// todo is in the list, with no "from", and ↑/↓ treat it as started; a
// todo not yet started doesn't move down past one started; a tick or
// untick that moves a row between the sections answers with the list,
// "Not yet" opened when the cursor goes into it; a sub-task starts no
// earlier than its todo; over SSH, a date before the start is refused.
#[tokio::test]
async fn starts_at_the_edges() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let later = today.checked_add(time::Duration::days(5)).ok_or("date")?;
    let sooner = today.checked_add(time::Duration::days(2)).ok_or("date")?;
    // Rent (1) starts later; Milk (2) below it.
    super::insert(&pool, crate::testing::ADA, "Rent", None).await?;
    super::insert(&pool, crate::testing::ADA, "Milk", None).await?;
    let res = app
        .clone()
        .oneshot(post(
            "/todos/1/edit",
            &format!("title=Rent&due={later}&starts={later}"),
            false,
        )?)
        .await?;
    assert_eq!(
        res.status(),
        StatusCode::SEE_OTHER,
        "a start on its due date"
    );

    // ↓ from Rent: Milk is on the other side, so nothing moves.
    app.clone()
        .oneshot(post("/todos/1/down", "", false)?)
        .await?;
    assert_eq!(
        count(&pool, "SELECT position FROM todos WHERE id = 1").await?,
        1
    );

    // Ticked early: the list answers (Rent moves into it), its cursor on
    // Rent, no "from"; ↑ from Milk now swaps with it.
    let res = app
        .clone()
        .oneshot(post("/todos/1/done", "done=on", true)?)
        .await?;
    let list = body_string(res).await?;
    assert!(list.starts_with(r#"<section id="todos">"#), "{list}");
    assert!(
        !list.contains(r#"id="not-yet""#) && !list.contains(r#"id="starts-1""#),
        "{list}"
    );
    assert!(
        list.contains(r#"id="done-1" name="done" checked autocomplete="off" autofocus"#),
        "{list}"
    );
    // Milk ↑ past the done-early Rent, ↓ back past it; Rent, done, ↓ past
    // Milk: each side check counts done as started.
    let at = |id: i64| {
        let pool = pool.clone();
        async move {
            count(
                &pool,
                &format!("SELECT position FROM todos WHERE id = {id}"),
            )
            .await
        }
    };
    app.clone().oneshot(post("/todos/2/up", "", false)?).await?;
    assert_eq!(at(2).await?, 1, "up past it");
    app.clone()
        .oneshot(post("/todos/2/down", "", false)?)
        .await?;
    assert_eq!(at(2).await?, 2, "down past it");
    app.clone()
        .oneshot(post("/todos/1/down", "", false)?)
        .await?;
    assert_eq!(at(1).await?, 2, "it moves too");
    // Unticked: back in "Not yet", opened, as the cursor's on it.
    let res = app
        .clone()
        .oneshot(post("/todos/1/done", "", true)?)
        .await?;
    let list = body_string(res).await?;
    assert!(list.contains(r#"<details id="not-yet" open>"#), "{list}");
    // ↑ there keeps it open (the cursor stays on the button); with all
    // else waiting, "Nothing to do now."
    exec(
        &pool,
        &format!("UPDATE todos SET starts = '{later}', due = '{later}' WHERE id = 2"),
    )
    .await?;
    let res = app.clone().oneshot(post("/todos/1/up", "", true)?).await?;
    let list = body_string(res).await?;
    assert!(list.contains(r#"<details id="not-yet" open>"#), "{list}");
    assert!(list.contains("<p>Nothing to do now.</p>"), "{list}");
    assert!(
        !list.contains("autofocus"),
        "the cursor stays on the button: {list}"
    );

    // A sub-task's earlier start doesn't start it before its todo.
    let sub = super::insert_subtask(&pool, crate::testing::ADA, 1, "Transfer")
        .await?
        .ok_or("sub-task")?;
    exec(
        &pool,
        &format!("UPDATE todos SET starts = '{sooner}' WHERE id = {sub}"),
    )
    .await?;
    let todos = super::todos(&pool, crate::testing::ADA).await?;
    let transfer = todos.iter().find(|t| t.id == sub).ok_or("transfer")?;
    assert_eq!(transfer.effective_starts, Some(later));

    // Over SSH, a date before its start is refused, not failed.
    let ctx = crate::testing::ssh(&pool, Some("ada")).await?;
    let refused = crate::todos::ssh::due(ctx, format!("1 {today}")).await?;
    assert!(
        matches!(&refused, sherwood::Outcome::Rejected(why) if why.starts_with("#1 starts")),
        "{refused:?}"
    );
    Ok(())
}

// Out of the way until it starts, everywhere but the calendar: the board
// counts it under To do; the map shows it from its start (a sub-task not
// before its todo's); a place's checklist keeps it in a closed "Not yet",
// opened when a tick there moves a row into it; SSH's list leaves it out
// with its sub-tasks, counted, and a later-starting sub-task says "from";
// SSH's map leaves it out.
#[tokio::test]
async fn waiting_todos_stay_out_of_the_way() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let days = |n: i64| -> Result<time::Date, BoxError> {
        Ok(today.checked_add(time::Duration::days(n)).ok_or("date")?)
    };
    let (soon, later) = (days(2)?, days(5)?);
    // Rent (1) waits until `later`, with Transfer (2) under it; Milk (3)
    // is for now, with Pay back (4) starting `soon`; all at Home.
    exec(
        &pool,
        &format!(
            "INSERT INTO places (user_id, name, lat, lon) VALUES (1, 'Home', 54.3, -2.7);
             INSERT INTO todos (user_id, title, position, starts) VALUES
                 (1, 'Rent', 1, '{later}');
             INSERT INTO todos (user_id, title, position, parent_id, starts) VALUES
                 (1, 'Transfer', 1, 1, NULL);
             INSERT INTO todos (user_id, title, position) VALUES (1, 'Milk', 2);
             INSERT INTO todos (user_id, title, position, parent_id, starts) VALUES
                 (1, 'Pay back', 1, 3, '{soon}');
             INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1), (1, 3, 1);"
        ),
    )
    .await?;
    let page = |uri: String| {
        let app = app.clone();
        async move { body_string(app.oneshot(get(&uri)?).await?).await }
    };

    let board = page("/board".to_owned()).await?;
    assert!(
        !board.contains(r#"id="card-1""#) && board.contains(r#"id="card-3""#),
        "{board}"
    );
    assert!(
        board.contains("<p data-waiting>1 not yet started</p>"),
        "{board}"
    );

    let map = |day: time::Date| page(format!("/map?day={day}"));
    let today_map = map(today).await?;
    assert!(
        today_map.contains("Milk")
            && !today_map.contains("Rent")
            && !today_map.contains("Pay back"),
        "{today_map}"
    );
    let start_day = map(later).await?;
    assert!(
        start_day.contains("Rent") && start_day.contains("Transfer (Rent)"),
        "{start_day}"
    );
    assert!(map(soon).await?.contains("Pay back (Milk)"));

    let place = page("/places/1".to_owned()).await?;
    let (now, waiting) = place
        .split_once(r#"<details id="here-not-yet">"#)
        .ok_or("no Not yet")?;
    assert!(
        now.contains("Milk") && !now.contains(r#"here-done-1""#),
        "{now}"
    );
    assert!(
        waiting.starts_with("<summary>Not yet (1)</summary>") && waiting.contains("Transfer"),
        "{waiting}"
    );
    // Ticked early, then unticked: back in "Not yet", opened.
    app.clone()
        .oneshot(post("/places/1/tick", "todo=1&done=on", true)?)
        .await?;
    let res = app
        .clone()
        .oneshot(post("/places/1/tick", "todo=1&done=", true)?)
        .await?;
    let contents = body_string(res).await?;
    assert!(
        contents.contains(r#"<details id="here-not-yet" open>"#),
        "{contents}"
    );

    let ssh = || crate::testing::ssh(&pool, Some("ada"));
    let list = super::ssh::text(ssh().await?).await?;
    let lines: Vec<String> = list.lines.iter().map(ToString::to_string).collect();
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("Rent") || l.contains("Transfer")),
        "{lines:?}"
    );
    assert!(lines.iter().any(|l| l == "1 not yet started"), "{lines:?}");
    let label = crate::dates::label(soon, today);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Pay back") && l.contains(&format!("· from {label}"))),
        "{lines:?}"
    );
    let map = crate::map::ssh::text(ssh().await?).await?;
    let lines: Vec<String> = map.lines.iter().map(ToString::to_string).collect();
    assert!(
        lines.iter().any(|l| l.contains("Milk")) && !lines.iter().any(|l| l.contains("Rent")),
        "{lines:?}"
    );
    Ok(())
}

// Waiting todos' edges: a checklist row says when it starts (a sub-task
// by its todo's), a tick on a sub-task inside "Not yet" keeps it open as
// an open one sent does, "Nothing to do here now." when all wait; the
// board counts under To do and says a moved card is off it; SSH's list
// hides a waiting todo's every level, "Nothing to do now."; SSH's map
// shows one starting today and counts the rest.
#[tokio::test]
async fn waiting_todos_at_the_edges() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let today = crate::dates::today();
    let later = today.checked_add(time::Duration::days(5)).ok_or("date")?;
    // Rent (1) > Transfer (2) > Receipt (3) wait; Milk (4) starts today;
    // Rent and Milk at Home (1), only Rent at Office (2).
    exec(
        &pool,
        &format!(
            "INSERT INTO places (user_id, name, lat, lon) VALUES (1, 'Home', 54.3, -2.7), (1, 'Office', 54.4, -2.8);
             INSERT INTO todos (user_id, title, position, starts) VALUES (1, 'Rent', 1, '{later}');
             INSERT INTO todos (user_id, title, position, parent_id) VALUES (1, 'Transfer', 1, 1);
             INSERT INTO todos (user_id, title, position, parent_id) VALUES (1, 'Receipt', 1, 2);
             INSERT INTO todos (user_id, title, position, starts) VALUES (1, 'Milk', 2, '{today}');
             INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1), (1, 4, 1), (1, 1, 2);"
        ),
    )
    .await?;
    let tick = |form: &'static str| {
        let app = app.clone();
        async move { body_string(app.oneshot(post("/places/1/tick", form, true)?).await?).await }
    };
    let label = crate::dates::label(later, today);
    let place = body_string(app.clone().oneshot(get("/places/1")?).await?).await?;
    assert!(place.contains(&format!(r#"<small id="starts-1" data-starts>from <time datetime="{later}">{label}</time></small>"#)), "{place}");
    assert!(
        place.contains(r#"id="starts-2""#),
        "Transfer by its todo's: {place}"
    );
    assert!(place.contains(r#"aria-describedby="starts-1""#), "{place}");
    assert!(
        tick("todo=2&done=on")
            .await?
            .contains(r#"<details id="here-not-yet" open>"#),
        "a sub-task's tick"
    );
    assert!(
        !tick("todo=4&done=on")
            .await?
            .contains(r#"<details id="here-not-yet" open>"#)
    );
    assert!(
        tick("todo=4&done=&open=on")
            .await?
            .contains(r#"<details id="here-not-yet" open>"#),
        "kept open"
    );
    let office = body_string(app.clone().oneshot(get("/places/2")?).await?).await?;
    assert!(
        office.contains("<p>Nothing to do here now.</p>"),
        "{office}"
    );

    let board = body_string(app.clone().oneshot(get("/board")?).await?).await?;
    let to_do = board
        .split(r#"id="column-doing""#)
        .next()
        .unwrap_or_default();
    assert!(
        to_do.contains("<p data-waiting>1 not yet started</p>"),
        "under To do: {board}"
    );
    let res = app
        .clone()
        .oneshot(post("/board/1/move", "to=todo", true)?)
        .await?;
    assert!(
        body_string(res)
            .await?
            .contains(">Moved Rent to To do; not yet started, so off the board.</p>")
    );

    let ssh = || crate::testing::ssh(&pool, Some("ada"));
    let map = crate::map::ssh::text(ssh().await?).await?;
    let lines: Vec<String> = map.lines.iter().map(ToString::to_string).collect();
    assert!(
        lines.iter().any(|l| l.contains("Milk")),
        "starting today: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l == "2 not yet started"),
        "Rent once though at two places, and Receipt (the map lists sub-tasks; Transfer's done): {lines:?}"
    );
    exec(
        &pool,
        &format!("UPDATE todos SET starts = '{later}' WHERE id = 4"),
    )
    .await?;
    let list = super::ssh::text(ssh().await?).await?;
    let lines: Vec<String> = list.lines.iter().map(ToString::to_string).collect();
    assert!(
        !lines.iter().any(|l| l.contains("Receipt")),
        "every level: {lines:?}"
    );
    assert!(lines.iter().any(|l| l == "Nothing to do now."), "{lines:?}");
    Ok(())
}

// On the month's last day: offered on the edit page, refused but for
// months and years from a month's last day, shown on the row, and kept by
// the next copy (30 April, then 31 May); an event likewise.
#[tokio::test]
async fn a_rule_keeps_to_the_months_last_day() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    let save = |uri: &'static str, form: &'static str| {
        let app = app.clone();
        async move { Ok::<_, BoxError>(app.oneshot(post(uri, form, false)?).await?) }
    };
    super::insert(&pool, crate::testing::ADA, "Rent", None).await?;
    let refused = save(
        "/todos/1/edit",
        "title=Rent&due=2027-04-29&repeat_from=due&repeat_every=1&repeat_unit=month&repeat_on=last",
    )
    .await?;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body_string(refused).await?;
    assert!(
        page.contains("Give it a month's last day as its date first."),
        "{page}"
    );
    assert!(
        page.contains(
            r#"id="repeat_on" name="repeat_on" value="last" checked autofocus aria-invalid="true""#
        ),
        "{page}"
    );
    let weekly = save(
        "/todos/1/edit",
        "title=Rent&due=2027-04-30&repeat_from=due&repeat_every=1&repeat_unit=week&repeat_on=last",
    )
    .await?;
    assert_eq!(weekly.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let after_done = save(
        "/todos/1/edit",
        "title=Rent&due=2027-04-30&repeat_from=done&repeat_every=1&repeat_unit=month&repeat_on=last",
    )
    .await?;
    assert_eq!(
        after_done.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "after done has no dates"
    );
    let res = save(
        "/todos/1/edit",
        "title=Rent&due=2027-04-30&repeat_from=due&repeat_every=1&repeat_unit=month&repeat_on=last",
    )
    .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    // Projected to each month's end (June's 30th, July's 31st).
    for (month, day) in [("2027-06", "2027-06-30"), ("2027-07", "2027-07-31")] {
        let page = body_string(
            app.clone()
                .oneshot(get(&format!("/calendar?month={month}"))?)
                .await?,
        )
        .await?;
        let grid = page
            .split(r#"<section id="agenda""#)
            .next()
            .unwrap_or_default();
        let on = day.rsplit('-').next().unwrap_or_default();
        assert!(
            grid.contains(&format!(
                r#"<time datetime="{day}">{on}</time><ul aria-label="Expected" data-projected>"#
            )),
            "{month}: {grid}"
        );
    }
    let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(form.contains(r#"value="last" checked"#), "{form}");
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains("↻ every month, on its last day</small>"),
        "{list}"
    );
    super::set_done(&pool, crate::testing::ADA, 1, true).await?;
    let copy = super::next_copy(&pool, crate::testing::ADA, 1)
        .await?
        .ok_or("copy")?;
    assert_eq!(
        count(&pool, &format!("SELECT count(*) FROM todos WHERE id = {copy} AND due = '2027-05-31' AND repeat_on = 'last'")).await?,
        1,
        "31 May, still on the last day"
    );

    Ok(())
}

// An event on the month's last day: on the calendar's 31 May from 30 April,
// refused from the 29th or weekly, ignored when it doesn't repeat, and
// kept through an edit.
#[tokio::test]
async fn an_event_keeps_to_the_months_last_day() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool).await?;
    let save = |uri: &'static str, form: &'static str| {
        let app = app.clone();
        async move { Ok::<_, BoxError>(app.oneshot(post(uri, form, false)?).await?) }
    };
    let res = save(
        "/events",
        "title=Payday&starts=2027-04-30&ends=&repeat_unit=month&repeat_every=1&place=&repeat_on=last",
    )
    .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let may = body_string(app.clone().oneshot(get("/calendar?month=2027-05")?).await?).await?;
    let grid = may
        .split(r#"<section id="agenda""#)
        .next()
        .unwrap_or_default();
    assert!(
        grid.contains(
            r#"<time datetime="2027-05-31">31</time><ul aria-label="Events" data-events>"#
        ),
        "{grid}"
    );
    let refused = save(
        "/events",
        "title=Payday&starts=2027-04-29&ends=&repeat_unit=month&repeat_every=1&place=&repeat_on=last",
    )
    .await?;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let weekly = save(
        "/events",
        "title=Payday&starts=2027-04-30&ends=&repeat_unit=week&repeat_every=1&place=&repeat_on=last",
    )
    .await?;
    assert_eq!(weekly.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Not repeating, the box is ignored, as the other repeat fields are.
    let once = save(
        "/events",
        "title=Party&starts=2027-04-29&ends=&repeat_unit=&repeat_every=1&place=&repeat_on=last",
    )
    .await?;
    assert_eq!(once.status(), StatusCode::SEE_OTHER);
    // Edited (a new title), Payday keeps to the last day: shown checked,
    // saved, still on 31 May.
    let form = body_string(app.clone().oneshot(get("/events/1/edit")?).await?).await?;
    assert!(form.contains(r#"value="last" checked"#), "{form}");
    let res = save(
        "/events/1/edit",
        "title=Pay+day&starts=2027-04-30&ends=&repeat_unit=month&repeat_every=1&place=&repeat_on=last",
    )
    .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let may = body_string(app.clone().oneshot(get("/calendar?month=2027-05")?).await?).await?;
    assert!(
        may.contains(
            r#"<time datetime="2027-05-31">31</time><ul aria-label="Events" data-events>"#
        ),
        "{may}"
    );
    Ok(())
}

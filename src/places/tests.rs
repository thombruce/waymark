// Router tests: requests through the whole site, on a fresh database.
// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#![allow(clippy::panic_in_result_fn)]

use axum::Router;
use axum::http::header::LOCATION;
use axum::http::{HeaderValue, StatusCode};
use tower::ServiceExt; // for `oneshot`

use crate::testing::*;

#[tokio::test]
async fn todos_can_be_at_named_places() -> TestResult {
    let app = test_app().await?;
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(page.contains("No places yet."), "{page}");

    // Adding: a name, an optional address; a blank name is refused.
    let res = app
        .clone()
        .oneshot(post(
            "/places",
            "name=Tesco+Kendal&address=Sandes+Ave%2C+Kendal",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    app.clone()
        .oneshot(post("/places", "name=Home&address=", false)?)
        .await?;
    let res = app
        .clone()
        .oneshot(post("/places", "name=+&address=", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let page = body_string(res).await?;
    assert!(page.contains("Add a name."), "{page}");
    assert!(page.contains(r#"id="name" name="name" value=" " required autocomplete="off" autofocus aria-invalid="true""#), "{page}");

    // A todo's edit page offers them; picking one shows on its row and
    // describes its checkbox.
    app.clone()
        .oneshot(post("/todos", "title=Milk&due=2099-10-01", false)?)
        .await?;
    let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(
        form.contains("<legend>Where (optional)</legend>") && !form.contains("None ticked"),
        "{form}"
    );
    assert!(
        form.contains(r#"<div><input type="checkbox" id="at-place-2" name="places" value="2"><label for="at-place-2">Home</label></div><div><input type="checkbox" id="at-place-1" name="places" value="1"><label for="at-place-1">Tesco Kendal</label></div>"#),
        "{form}"
    );
    let res = app
        .clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Milk&due=2099-10-01&places=1",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"<small id="place-1" data-place>at Tesco Kendal</small>"#),
        "{list}"
    );
    assert!(
        list.contains(r#"aria-describedby="place-1 due-1""#),
        "{list}"
    );
    let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(
        form.contains(r#"name="places" value="1" checked>"#),
        "{form}"
    );

    // A place that isn't in the list is refused.
    let res = app
        .clone()
        .oneshot(post("/todos/1/edit", "title=Milk&due=&places=99", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let form = body_string(res).await?;
    assert!(form.contains("Pick places from the list."), "{form}");
    assert!(
        form.contains(r#"<fieldset id="place" aria-describedby="place-error">"#)
            && form.contains(
                r#"id="at-place-2" name="places" value="2" autofocus aria-invalid="true" aria-describedby="place-error">"#
            ),
        "{form}"
    );

    // The places page lists each with its address and todos.
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(page.contains(r#"<a href="/places/1">Tesco Kendal</a> <small data-address>Sandes Ave, Kendal</small> <small data-unlocated>· Not found on the map; edit it to try again.</small><ul><li><a href="/todos/1/edit">Milk</a>"#), "{page}");
    assert!(
        page.contains(r#"<a href="/places/2">Home</a></li>"#),
        "{page}"
    );

    // A done todo says so in words there, not only struck through.
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", false)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(page.contains("<s>Milk</s></a> (done)</li>"), "{page}");

    // Renaming shows everywhere; deleting leaves the todo, placeless.
    app.clone()
        .oneshot(post("/places/1/edit", "name=Tesco&address=", false)?)
        .await?;
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(list.contains(">at Tesco</small>"), "{list}");
    let res = app
        .clone()
        .oneshot(post("/places/1/delete", "", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(!list.contains("data-place"), "{list}");
    assert_eq!(titles(&app).await?, ["Milk"]);
    let res = app.clone().oneshot(get("/places/1/edit")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn place_names_are_unique_ignoring_case() -> TestResult {
    let app = test_app().await?;
    app.clone()
        .oneshot(post("/places", "name=Tesco+Kendal&address=", false)?)
        .await?;
    app.clone()
        .oneshot(post("/places", "name=Home&address=", false)?)
        .await?;
    let res = app
        .clone()
        .oneshot(post("/places", "name=HOME&address=", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_string(res)
            .await?
            .contains("You already have a place with that name.")
    );
    let res = app
        .clone()
        .oneshot(post("/places/2/edit", "name=tesco+kendal&address=", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    Ok(())
}

#[tokio::test]
async fn places_are_located_from_their_addresses() -> TestResult {
    let app = test_app().await?;
    let places =
        |app: Router| async move { body_string(app.oneshot(get("/places")?).await?).await };
    // Saving with an address redirects to its locate page (a GET, so a
    // reload searches again rather than re-posting); its answer.
    let save = |app: Router, uri: &'static str, form: &'static str| async move {
        let res = app.clone().oneshot(post(uri, form, false)?).await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER, "{uri} {form}");
        let to = res
            .headers()
            .get(LOCATION)
            .ok_or("no Location")?
            .to_str()?
            .to_owned();
        // Done unless it's to the locate page (the list after an add,
        // the place's page after an edit).
        if !to.ends_with("/locate") {
            return Ok::<_, BoxError>((to, StatusCode::SEE_OTHER, String::new()));
        }
        let res = app.oneshot(get(&to)?).await?;
        let status = res.status();
        Ok((to, status, body_string(res).await?))
    };

    // One match: stored, linked on the list, credited.
    let (to, status, _) = save(app.clone(), "/places", "name=Town&address=Kendal").await?;
    assert_eq!(
        (to.as_str(), status),
        ("/places/1/locate", StatusCode::SEE_OTHER)
    );
    let page = places(app.clone()).await?;
    assert!(page.contains(r#"<a href="https://www.openstreetmap.org/?mlat=54.33&amp;mlon=-2.75#map=17/54.33/-2.75" aria-label="Map of Town">Map</a>"#), "{page}");
    assert!(page.contains("OpenStreetMap contributors"), "{page}");
    // Located, its locate page searches no more: straight back.
    let res = app.clone().oneshot(get("/places/1/locate")?).await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);

    // Several: "Which one?", the place already saved; picking stores it.
    let (_, status, which) = save(app.clone(), "/places", "name=Shop&address=Tesco").await?;
    assert_eq!(status, StatusCode::OK);
    assert!(
        which.contains("<legend>Several places match “Tesco”. Which is Shop?</legend>"),
        "{which}"
    );
    assert!(which.contains(r#"<input type="radio" id="pick-0" name="pick" value="54.32,-2.74" required><label for="pick-0">Tesco, Sandes Avenue, Kendal</label><a href="https://www.openstreetmap.org/?mlat=54.32&amp;mlon=-2.74#map=17/54.32/-2.74" target="_blank" rel="noopener" aria-label="Map of Tesco, Sandes Avenue, Kendal, in a new tab">Map<span aria-hidden="true"> ↗</span></a>"#), "{which}");
    assert!(
        which.contains(
            r#"action="/places/2/locate"><input type="hidden" name="address" value="Tesco">"#
        ),
        "{which}"
    );
    let res = app
        .clone()
        .oneshot(post(
            "/places/2/locate",
            "pick=54.32%2C-2.74&address=Tesco",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert!(
        places(app.clone())
            .await?
            .contains("mlat=54.32&amp;mlon=-2.74")
    );
    // Renaming keeps a picked point: no new search, no "Which one?".
    let (to, _, _) = save(app.clone(), "/places/2/edit", "name=Big+shop&address=Tesco").await?;
    assert_eq!(to, "/places/2");
    assert!(
        places(app.clone())
            .await?
            .contains("mlat=54.32&amp;mlon=-2.74")
    );
    // A point off the globe is refused; a place that's gone is a 404;
    // none of these clears it.
    let res = app
        .clone()
        .oneshot(post(
            "/places/2/locate",
            "pick=91%2C0&address=Tesco",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let res = app
        .clone()
        .oneshot(post("/places/99/locate", "pick=&address=Tesco", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let res = app.clone().oneshot(get("/places/99/locate")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    app.clone()
        .oneshot(post("/places/2/locate", "pick=&address=Tesco", false)?)
        .await?;
    assert!(!places(app.clone()).await?.contains("mlat=54.32"));

    // None, or a geocoder that fails: saved, off the map, said so.
    save(app.clone(), "/places", "name=Nowhere&address=Atlantis").await?;
    save(app.clone(), "/places", "name=Down&address=broken").await?;
    let page = places(app.clone()).await?;
    assert_eq!(page.matches("data-unlocated").count(), 3, "{page}");

    // A new address is located afresh; clearing it forgets the point.
    save(app.clone(), "/places/1/edit", "name=Town&address=Atlantis").await?;
    assert!(!places(app.clone()).await?.contains("mlat=54.33"));
    save(app.clone(), "/places/3/edit", "name=Nowhere&address=Kendal").await?;
    assert!(places(app.clone()).await?.contains("Map of Nowhere"));
    save(app.clone(), "/places/3/edit", "name=Nowhere&address=").await?;
    assert!(!places(app.clone()).await?.contains("Map of Nowhere"));
    Ok(())
}

#[tokio::test]
async fn without_a_geocoder_places_stay_off_the_map() -> TestResult {
    let app = crate::testing::app_with(database().await?, None).await?;
    app.clone()
        .oneshot(post("/places", "name=Town&address=Kendal", false)?)
        .await?;
    let res = app.clone().oneshot(get("/places/1/locate")?).await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/places/1"[..])
    );
    let page = body_string(app.oneshot(get("/places")?).await?).await?;
    assert!(page.contains("data-unlocated"), "{page}");
    Ok(())
}

#[tokio::test]
async fn places_have_kinds() -> TestResult {
    let app = kinded().await?;
    // Ticked and new together; a new one named like an existing one,
    // ignoring case, is that one.
    app.clone()
        .oneshot(post(
            "/places/2/edit",
            "name=Co-op&address=&kinds=1&new_kind=bakery",
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post(
            "/places/1/edit",
            "name=Tesco&address=&kinds=1&new_kind=SUPERMARKET",
            false,
        )?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(page.contains(r#"<ul id="kinds"><li><a href="/kinds/2/edit">bakery</a> <small data-kind-places>Co-op</small></li><li><a href="/kinds/1/edit">supermarket</a> <small data-kind-places>Co-op, Tesco</small></li></ul>"#), "{page}");
    let form = body_string(app.clone().oneshot(get("/places/2/edit")?).await?).await?;
    assert!(form.contains(r#"<input type="checkbox" id="kind-1" name="kinds" value="1" checked><label for="kind-1">supermarket</label>"#), "{form}");
    assert!(
        form.contains(r#"<input type="checkbox" id="kind-2" name="kinds" value="2" checked>"#),
        "{form}"
    );

    // Unticked, it's no longer one; unknown ids are ignored.
    app.clone()
        .oneshot(post(
            "/places/1/edit",
            "name=Tesco&address=&kinds=99",
            false,
        )?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(
        page.contains("supermarket</a> <small data-kind-places>Co-op</small>"),
        "{page}"
    );

    // A new kind's name is checked like any.
    let res = app
        .clone()
        .oneshot(post(
            "/places/1/edit",
            "name=Tesco&address=&new_kind=%1B",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let form = body_string(res).await?;
    assert!(
        form.contains(r#"<div id="new_kind-error" role="alert">"#),
        "{form}"
    );
    // At its field, in the fieldset, not above the name.
    let (legend, error) = (form.find("<legend>"), form.find("new_kind-error\" role"));
    assert!(legend.is_some() && legend < error, "{form}");
    assert!(
        form.contains(r#"autofocus aria-invalid="true" aria-describedby="new_kind-error""#),
        "{form}"
    );

    // Renaming: to another kind's name is refused.
    let res = app
        .clone()
        .oneshot(post("/kinds/2/edit", "name=Supermarket", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body_string(res)
            .await?
            .contains("You already have a kind with that name.")
    );
    app.clone()
        .oneshot(post("/kinds/2/edit", "name=baker", false)?)
        .await?;
    // Deleting: places stop being it.
    app.clone()
        .oneshot(post("/kinds/1/delete", "", false)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(page.contains(r#"<ul id="kinds"><li><a href="/kinds/2/edit">baker</a> <small data-kind-places>Co-op</small></li></ul>"#), "{page}");
    let res = app.oneshot(get("/kinds/1/edit")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn todos_can_be_at_a_kind_of_place() -> TestResult {
    let app = kinded().await?;
    app.clone()
        .oneshot(post("/todos", "title=Milk&due=", false)?)
        .await?;
    // The picker offers places and kinds.
    let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(form.contains(r#"<input type="checkbox" id="at-kind-1" name="kinds" value="1"><label for="at-kind-1">any supermarket</label>"#), "{form}");
    // At a kind: the row says so, and its checkbox is described by it.
    let res = app
        .clone()
        .oneshot(post("/todos/1/edit", "title=Milk&due=&kinds=1", false)?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(r#"<small id="place-1" data-place>at any supermarket</small>"#),
        "{list}"
    );
    assert!(list.contains(r#"aria-describedby="place-1""#), "{list}");
    let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
    assert!(
        form.contains(r#"name="kinds" value="1" checked>"#),
        "{form}"
    );
    // A kind or place not in the lists is refused.
    for at in ["kinds=99", "places=99"] {
        let form = format!("title=Milk&due=&{at}");
        let res = app
            .clone()
            .oneshot(post("/todos/1/edit", &form, false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{at}");
    }
    // Both a place and a kind: either will do.
    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Milk&due=&places=2&kinds=1",
            false,
        )?)
        .await?;
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(
        list.contains(">at Co-op or any supermarket</small>"),
        "{list}"
    );
    // A place instead: the saved set is replaced, the kind goes.
    app.clone()
        .oneshot(post("/todos/1/edit", "title=Milk&due=&places=2", false)?)
        .await?;
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(list.contains(">at Co-op</small>"), "{list}");

    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Groceries&due=&kinds=1",
            false,
        )?)
        .await?;

    // Deleting the kind leaves the todo without one.
    app.clone()
        .oneshot(post("/kinds/1/delete", "", false)?)
        .await?;
    let list = body_string(app.oneshot(get("/todos")?).await?).await?;
    assert!(!list.contains("at any supermarket"), "{list}");
    assert!(
        list.contains(r#"<label for="done-1">Groceries</label><a href="/todos/1/edit""#),
        "{list}"
    );
    Ok(())
}

#[tokio::test]
async fn sub_tasks_take_their_parents_kind() -> TestResult {
    let app = kinded().await?;
    app.clone()
        .oneshot(post("/todos", "title=Groceries&due=", false)?)
        .await?;
    // A sub-task takes its parent's kind, unless it has a place or kind
    // of its own.
    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Groceries&due=&kinds=1",
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/todos/1/subtasks", "title=Bread", false)?)
        .await?;
    let form = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(
        form.contains("None ticked: same as Groceries (any supermarket)."),
        "{form}"
    );
    app.clone()
        .oneshot(post("/todos/2/edit", "title=Bread&due=&places=2", false)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(page.contains(">Bread (Groceries)</a>"), "{page}");

    // Its own kind overrides its parent's place: not listed at Tesco.
    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Groceries&due=&places=1",
            false,
        )?)
        .await?;
    app.clone()
        .oneshot(post("/todos/2/edit", "title=Bread&due=&kinds=1", false)?)
        .await?;
    let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert!(
        page.contains(">Groceries</a>") && !page.contains("Bread"),
        "{page}"
    );
    app.clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Groceries&due=&kinds=1",
            false,
        )?)
        .await?;
    Ok(())
}

#[tokio::test]
async fn kinds_hold_through_a_refusal_and_never_join_a_place() -> TestResult {
    let pool = database().await?;
    let app = app_on(pool.clone()).await?;
    for name in ["Tesco", "Co-op"] {
        app.clone()
            .oneshot(post("/places", &format!("name={name}&address="), false)?)
            .await?;
    }
    app.clone()
        .oneshot(post(
            "/places/1/edit",
            "name=Tesco&address=&new_kind=supermarket",
            false,
        )?)
        .await?;
    // A refused save (the name taken) keeps what was ticked and typed.
    let res = app
        .clone()
        .oneshot(post(
            "/places/2/edit",
            "name=Tesco&address=&kinds=1&new_kind=bakery",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let form = body_string(res).await?;
    assert!(
        form.contains(r#"name="kinds" value="1" checked>"#),
        "{form}"
    );
    assert!(form.contains(r#"name="new_kind" value="bakery""#), "{form}");

    crate::todos::insert(&pool, crate::testing::ADA, "Milk", None).await?;

    // On the map, a sub-task with a kind of its own isn't pinned at its
    // parent's place.
    crate::testing::exec(
        &pool,
        "UPDATE places SET lat = 54.3, lon = -2.7 WHERE id = 1",
    )
    .await?;
    crate::testing::exec(
        &pool,
        "UPDATE todos SET title = 'Groceries' WHERE id = 1;
         INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1)",
    )
    .await?;
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Bread").await?;
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Cake").await?;
    // (A bakery: Tesco isn't one, so it's at no pinned place.)
    crate::testing::exec(
        &pool,
        "INSERT INTO kinds (user_id, name) VALUES (1, 'bakery')",
    )
    .await?;
    crate::testing::exec(
        &pool,
        "INSERT INTO todo_kinds (user_id, todo_id, kind_id) VALUES (1, 3, 2)",
    )
    .await?;
    let page = body_string(app.oneshot(get("/map")?).await?).await?;
    assert!(page.contains(">Bread (Groceries)</a>"), "{page}");
    assert!(!page.contains("Cake"), "{page}");
    Ok(())
}

#[tokio::test]
async fn a_place_lists_everything_that_can_be_done_there() -> TestResult {
    let (app, _pool) = stocked().await?;
    let page = body_string(app.clone().oneshot(get("/places/1")?).await?).await?;
    assert!(
        page.contains("<h1>Tesco</h1>") && page.contains("<p data-kinds>Kinds: supermarket</p>"),
        "{page}"
    );
    assert!(
        page.contains(r#"<a href="/places/1/edit">Edit place</a>"#),
        "{page}"
    );
    // At it, at its kind, and Groceries with the sub-task it gives its
    // place to; Eggs on its own, labelled; not Cake (a bakery) or Chores.
    assert_eq!(
        here_labels(&page),
        ["Milk", "Stamps", "Groceries", "Bread", "Eggs (Chores)"]
    );
    assert!(
        page.contains(
            r#"<label for="here-done-1">Milk</label> <small id="here-via-1" data-via>any supermarket</small>"#
        ),
        "{page}"
    );

    // Ticks are posted by the section, queued, and swap its contents; the
    // forms post without JS; a failure has a status line;
    // the checkbox is described by its kind (and date, when due); no
    // credit without an address.
    assert!(page.contains(r#"<section id="here" hx-post="/places/1/tick" hx-trigger="change" hx-target="this" hx-swap="innerHTML" hx-sync="this:queue all""#), "{page}");
    assert!(
        page.contains(
            r#"<form method="post" action="/places/1/tick"><input type="checkbox" id="here-done-1""#
        ),
        "{page}"
    );
    assert!(
        page.contains(r#"<div id="here-status" role="alert"></div><section id="here""#),
        "{page}"
    );
    assert!(
        page.contains(
            r#"id="here-done-1" name="done" data-todo="1" autocomplete="off" aria-describedby="here-via-1""#
        ),
        "{page}"
    );
    assert!(!page.contains("Nominatim"), "{page}");

    let page = body_string(app.clone().oneshot(get("/places/2")?).await?).await?;
    assert!(
        here_labels(&page).contains(&"Cake (Groceries)".to_owned()),
        "{page}"
    );
    let res = app.clone().oneshot(get("/places/9")?).await?;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn ticking_at_a_place_sinks_what_is_done() -> TestResult {
    let (app, pool) = stocked().await?;
    // Ticking answers with the checklist, the done sinking.
    let res = app
        .clone()
        .oneshot(post("/places/1/tick", "todo=1&done=on", true)?)
        .await?;
    let list = body_string(res).await?;
    // Its contents only: the section stays, so a late answer still lands.
    assert!(list.starts_with("<ul>"), "{list}");
    assert_eq!(
        here_labels(&list),
        ["Stamps", "Groceries", "Bread", "Eggs (Chores)", "Milk"]
    );
    assert!(
        list.contains(r#"id="here-done-1" name="done" checked"#),
        "{list}"
    );
    // As htmx sends an unticking (done empty): unticked.
    let res = app
        .clone()
        .oneshot(post("/places/1/tick", "todo=1&done=", true)?)
        .await?;
    let list = body_string(res).await?;
    assert!(
        list.contains(r#"id="here-done-1" name="done" data-todo="1""#),
        "{list}"
    );
    app.clone()
        .oneshot(post("/places/1/tick", "todo=1&done=on", true)?)
        .await?;
    // Without JS, back to the page.
    let res = app
        .clone()
        .oneshot(post("/places/1/tick", "todo=2&done=on", false)?)
        .await?;
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/places/1"[..])
    );
    // A failed tick goes to the status line, the checklist kept.
    crate::testing::exec(&pool, "DROP TABLE place_kinds").await?;
    let res = app
        .clone()
        .oneshot(post("/places/1/tick", "todo=1", true)?)
        .await?;
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let retarget = res.headers().get("hx-retarget").map(HeaderValue::as_bytes);
    assert_eq!(retarget, Some(&b"#here-status"[..]));
    Ok(())
}

#[tokio::test]
async fn a_places_checklist_shows_a_repeating_todos_next_not_its_history() -> TestResult {
    let (app, pool) = shops().await?;
    crate::todos::insert(&pool, crate::testing::ADA, "Stamps", None).await?;
    crate::testing::exec(
        &pool,
        "UPDATE todos SET repeat_every = 1, repeat_unit = 'month', repeat_from = 'done';
         INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1)",
    )
    .await?;
    app.clone()
        .oneshot(post("/places/1/tick", "todo=1&done=on", true)?)
        .await?;
    let page = body_string(app.oneshot(get("/places/1")?).await?).await?;
    assert_eq!(here_labels(&page), ["Stamps"]);
    assert!(
        page.contains(r#"id="here-done-2" name="done" data-todo="2""#),
        "{page}"
    );
    Ok(())
}

// A new kind named as an existing one in another case is that kind.
#[tokio::test]
async fn a_new_kind_in_another_case_is_the_same_kind() -> TestResult {
    let app = kinded().await?;
    let res = app
        .clone()
        .oneshot(post(
            "/places/2/edit",
            "name=Co-op&address=&new_kind=SUPERMARKET",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let page = body_string(app.oneshot(get("/places")?).await?).await?;
    // No second kind (the unique index on names, ignoring case), and the
    // one there is linked to both places (the lookup by name, likewise).
    assert!(!page.contains("SUPERMARKET"), "{page}");
    assert!(page.contains("Co-op, Tesco"), "{page}");
    Ok(())
}

// A "Which one?" answered after the place's address has changed is for
// the old address: its point isn't stored, and the new address's point
// (looked up on its own save) is kept.
#[tokio::test]
async fn a_stale_pick_leaves_a_place_alone() -> TestResult {
    let app = test_app().await?;
    // Several match "Tesco": the list is shown, not yet answered.
    app.clone()
        .oneshot(post("/places", "name=Shop&address=Tesco", false)?)
        .await?;
    // The address changes, to one found once: located there.
    app.clone()
        .oneshot(post("/places/1/edit", "name=Shop&address=Kendal", false)?)
        .await?;
    app.clone().oneshot(get("/places/1/locate")?).await?;
    let res = app
        .clone()
        .oneshot(post(
            "/places/1/locate",
            "pick=54.32%2C-2.74&address=Tesco",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        res.headers().get(LOCATION).map(HeaderValue::as_bytes),
        Some(&b"/places/1"[..])
    );
    // Kendal's point kept; the old list's not stored.
    let page = body_string(app.oneshot(get("/places")?).await?).await?;
    assert!(page.contains("mlat=54.33&amp;mlon=-2.75"), "{page}");
    assert!(!page.contains("mlat=54.32"), "{page}");
    Ok(())
}

// A todo at a place and a kind (Home, or any bakery): on each place's
// checklist (by kind, saying so), at each on the map; its sub-task takes
// the whole set; its next copy keeps it.
#[tokio::test]
async fn a_todo_can_be_at_places_and_kinds_at_once() -> TestResult {
    let (app, pool) = shops().await?;
    crate::todos::insert(&pool, crate::testing::ADA, "Bread", None).await?;
    let res = app
        .clone()
        .oneshot(post(
            "/todos/1/edit",
            "title=Bread&due=&places=3&places=3&kinds=2&kinds=2&repeat_from=done&repeat_every=1&repeat_unit=week",
            false,
        )?)
        .await?;
    assert_eq!(
        res.status(),
        StatusCode::SEE_OTHER,
        "an id given twice, once"
    );
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Rye").await?;
    let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    assert!(list.contains(">at Home or any bakery</small>"), "{list}");

    let home = body_string(app.clone().oneshot(get("/places/3")?).await?).await?;
    assert_eq!(here_labels(&home), ["Bread", "Rye"], "{home}");
    assert!(!home.contains("data-via"), "at Home itself: {home}");
    let coop = body_string(app.clone().oneshot(get("/places/2")?).await?).await?;
    assert_eq!(here_labels(&coop), ["Bread", "Rye"], "{coop}");
    assert!(coop.contains("data-via>any bakery</small>"), "{coop}");
    let tesco = body_string(app.clone().oneshot(get("/places/1")?).await?).await?;
    assert!(here_labels(&tesco).is_empty(), "not a bakery: {tesco}");

    let map = body_string(app.clone().oneshot(get("/map")?).await?).await?;
    assert_eq!(
        map.matches(">Bread</a>").count(),
        2,
        "Home and Co-op: {map}"
    );

    // A sub-task with places of its own (Tesco and Co-op): listed under
    // each on the places page.
    let oat = crate::todos::insert_subtask(&pool, crate::testing::ADA, 1, "Oat")
        .await?
        .ok_or("Oat")?;
    app.clone()
        .oneshot(post(
            &format!("/todos/{oat}/edit"),
            "title=Oat&due=&places=1&places=2",
            false,
        )?)
        .await?;
    let places = body_string(app.clone().oneshot(get("/places")?).await?).await?;
    assert_eq!(places.matches(">Oat (Bread)</a>").count(), 2, "{places}");
    let rye = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
    assert!(
        rye.contains(r#"<fieldset id="place" aria-describedby="place-same">"#)
            && rye.contains(
                r#"<small id="place-same">None ticked: same as Bread (Home or any bakery).</small>"#
            ),
        "{rye}"
    );

    // Ticked, its next copy is at both again, and so is its sub-task's.
    app.clone()
        .oneshot(post("/todos/1/done", "done=on", false)?)
        .await?;
    let links = count(
        &pool,
        "WITH c AS (SELECT MAX(id) AS id FROM todos WHERE title = 'Bread')
         SELECT (SELECT COUNT(*) FROM todo_places, c WHERE todo_id = c.id AND place_id = 3)
              + (SELECT COUNT(*) FROM todo_kinds, c WHERE todo_id = c.id AND kind_id = 2)",
    )
    .await?;
    assert_eq!(links, 2, "the copy's where");
    let coop = body_string(app.clone().oneshot(get("/places/2")?).await?).await?;
    assert_eq!(
        here_labels(&coop),
        ["Bread", "Rye", "Oat"],
        "the copy's: {coop}"
    );
    let tesco = body_string(app.oneshot(get("/places/1")?).await?).await?;
    assert_eq!(
        here_labels(&tesco),
        ["Oat (Bread)"],
        "its sub-task's own: {tesco}"
    );
    Ok(())
}

// Why it's here names only the kinds this place is, as alternatives, and
// nothing when it's at the place itself: Milk (any supermarket or bakery)
// at Tesco, a supermarket, and Co-op, both; Cake (Co-op, or any bakery) at
// Co-op.
#[tokio::test]
async fn why_its_here_names_only_this_places_kinds() -> TestResult {
    let (app, pool) = shops().await?;
    for (title, at) in [("Milk", "kinds=1&kinds=2"), ("Cake", "places=2&kinds=2")] {
        let id = crate::todos::insert(&pool, crate::testing::ADA, title, None).await?;
        app.clone()
            .oneshot(post(
                &format!("/todos/{id}/edit"),
                &format!("title={title}&due=&{at}"),
                false,
            )?)
            .await?;
    }
    let tesco = body_string(app.clone().oneshot(get("/places/1")?).await?).await?;
    assert!(
        tesco.contains("data-via>any supermarket</small>"),
        "{tesco}"
    );
    // Co-op is both: each said.
    let coop = body_string(app.clone().oneshot(get("/places/2")?).await?).await?;
    assert!(
        coop.contains("data-via>any bakery or any supermarket</small>"),
        "{coop}"
    );
    // And on the map, web and SSH: Milk at Co-op as both.
    let map = body_string(app.clone().oneshot(get("/map")?).await?).await?;
    assert!(
        map.contains("data-via>any bakery or any supermarket</small>"),
        "{map}"
    );
    let ssh = crate::map::ssh::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
    let ssh: Vec<String> = ssh.lines.iter().map(ToString::to_string).collect();
    let ssh = ssh.join("\n");
    assert!(ssh.contains("· any bakery or any supermarket"), "{ssh}");
    let cake = map.split(">Cake</a>").nth(1).unwrap_or_default();
    assert!(
        !cake
            .split("</li>")
            .next()
            .unwrap_or_default()
            .contains("data-via"),
        "at Co-op itself: {map}"
    );
    let coop = body_string(app.clone().oneshot(get("/places/2")?).await?).await?;
    let cake = coop.split(">Cake</label>").nth(1).unwrap_or_default();
    assert!(
        !cake
            .split("</li>")
            .next()
            .unwrap_or_default()
            .contains("data-via"),
        "{coop}"
    );
    Ok(())
}

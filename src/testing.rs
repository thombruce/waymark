// Test helpers shared by the features' router tests: an app on a fresh
// in-memory database, requests as a browser sends them, and fixtures.
use crate::{connect, site};
use axum::Router;
use axum::body::Body;
use axum::http::header::{CONTENT_TYPE, LOCATION};
use axum::http::{HeaderValue, Request, StatusCode};
use axum::response::Response;
use tower::ServiceExt; // for `oneshot`

pub type TestResult = Result<(), BoxError>;

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

// A fresh, migrated database per test: sqlx names each `sqlite::memory:`
// uniquely, shared by the pool's connections.
pub async fn test_app() -> Result<Router, BoxError> {
    app_on(connect("sqlite::memory:").await?).await
}

pub async fn app_on(pool: sqlx::SqlitePool) -> Result<Router, BoxError> {
    let site = site(pool, Some(geocoder().await?));
    Ok(site.router(&site.load()?))
}

// A stand-in geocoder on a local port, answering by the address:
// "Kendal" one match, "Tesco" two, "broken" a 500, anything else none.
pub async fn geocoder() -> Result<crate::places::geocode::Geocoder, BoxError> {
    use axum::extract::Query;
    use std::collections::HashMap;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let search = |Query(query): Query<HashMap<String, String>>| async move {
        let one = r#"{"lat":"54.33","lon":"-2.75","display_name":"Kendal, Cumbria"}"#;
        let other =
            r#"{"lat":"54.32","lon":"-2.74","display_name":"Tesco, Sandes Avenue, Kendal"}"#;
        match query.get("q").map(String::as_str) {
            Some("Kendal") => (StatusCode::OK, format!("[{one}]")),
            Some("Tesco") => (StatusCode::OK, format!("[{other},{one}]")),
            Some("broken") => (StatusCode::INTERNAL_SERVER_ERROR, String::new()),
            _ => (StatusCode::OK, "[]".to_owned()),
        }
    };
    let app = Router::new().route("/search", axum::routing::get(search));
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(crate::places::geocode::Geocoder::new(
        &url,
        None,
        std::time::Duration::ZERO,
    )?)
}

pub async fn body_string(res: Response) -> Result<String, BoxError> {
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await?;
    Ok(String::from_utf8(bytes.to_vec())?)
}

pub fn get(uri: &str) -> Result<Request<Body>, axum::http::Error> {
    Request::builder().uri(uri).body(Body::empty())
}

// A same-origin form post, as a browser sends it; `htmx` adds what htmx
// adds for a fragment request.
pub fn post(uri: &str, form: &str, htmx: bool) -> Result<Request<Body>, axum::http::Error> {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin");
    let req = if htmx {
        req.header("hx-request", "true")
    } else {
        req
    };
    req.body(Body::from(form.to_owned()))
}

// The todos' titles in list order, read from the page.
pub async fn titles(app: &Router) -> Result<Vec<String>, BoxError> {
    let body = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
    Ok(body
        .split(r#"<li id="todo-"#)
        .skip(1)
        .filter_map(|li| li.split(r#"<label for="done-"#).nth(1))
        .filter_map(|rest| rest.split_once('>'))
        .filter_map(|(_, rest)| rest.split("</label>").next())
        .map(str::to_owned)
        .collect())
}

// "Pick up groceries" (1) with sub-tasks Milk (2) and Bread (3), then
// "Post the letter" (4), added as a browser would without JS.
pub async fn groceries() -> Result<Router, BoxError> {
    let app = test_app().await?;
    app.clone()
        .oneshot(post("/todos", "title=Pick+up+groceries&due=", false)?)
        .await?;
    // Adding (a plain post returns to the list, the parent open).
    for title in ["Milk", "Bread"] {
        let res = app
            .clone()
            .oneshot(post("/todos/1/subtasks", &format!("title={title}"), false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get(LOCATION).map(HeaderValue::as_bytes),
            Some(&b"/todos?open=1"[..])
        );
    }
    app.clone()
        .oneshot(post("/todos", "title=Post+the+letter&due=", false)?)
        .await?;
    Ok(app)
}

// Places Tesco (1) and Co-op (2), Tesco a supermarket (kind 1).
pub async fn kinded() -> Result<Router, BoxError> {
    let app = test_app().await?;
    for name in ["Tesco", "Co-op"] {
        app.clone()
            .oneshot(post("/places", &format!("name={name}&address="), false)?)
            .await?;
    }
    let res = app
        .clone()
        .oneshot(post(
            "/places/1/edit",
            "name=Tesco&address=&new_kind=supermarket",
            false,
        )?)
        .await?;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    Ok(app)
}

// Located places Tesco (1) and Co-op (2), supermarkets (kind 1), and
// Home (3); Co-op also a bakery (kind 2).
pub async fn shops() -> Result<(Router, sqlx::SqlitePool), BoxError> {
    let pool = connect("sqlite::memory:").await?;
    sqlx::query(
        "INSERT INTO places (name, lat, lon) VALUES
            ('Tesco', 54.32, -2.74), ('Co-op', 54.33, -2.75), ('Home', 54.30, -2.80);
         INSERT INTO kinds (name) VALUES ('supermarket'), ('bakery');
         INSERT INTO place_kinds (place_id, kind_id) VALUES (1, 1), (2, 1), (2, 2);",
    )
    .execute(&pool)
    .await?;
    Ok((app_on(pool.clone()).await?, pool))
}

// On shops(): Milk (1, any supermarket), Stamps (2, Tesco), Groceries
// (3, Tesco) with Bread (5, its place) and Cake (6, a bakery), Chores
// (4, Home) with Eggs (7, any supermarket).
pub async fn stocked() -> Result<(Router, sqlx::SqlitePool), BoxError> {
    let (app, pool) = shops().await?;
    for title in ["Milk", "Stamps", "Groceries", "Chores"] {
        crate::todos::insert(&pool, title, None).await?;
    }
    crate::todos::insert_subtask(&pool, 3, "Bread").await?; // 5: Groceries' place
    crate::todos::insert_subtask(&pool, 3, "Cake").await?; // 6: a bakery
    crate::todos::insert_subtask(&pool, 4, "Eggs").await?; // 7: any supermarket
    sqlx::query(
        "UPDATE todos SET kind_id = 1 WHERE id IN (1, 7);
         UPDATE todos SET place_id = 1 WHERE id IN (2, 3);
         UPDATE todos SET place_id = 3 WHERE id = 4;
         UPDATE todos SET kind_id = 2 WHERE id = 6;",
    )
    .execute(&pool)
    .await?;
    Ok((app, pool))
}

// A place page's checklist titles, in order.
pub fn here_labels(page: &str) -> Vec<String> {
    page.split(r#"<label for="here-done-"#)
        .skip(1)
        .filter_map(|rest| rest.split_once('>'))
        .filter_map(|(_, rest)| rest.split("</label>").next())
        .map(str::to_owned)
        .collect()
}

// Days from today, as stored.
pub fn days_on(days: i32) -> Result<String, BoxError> {
    let today = crate::dates::today();
    let julian = today.to_julian_day().checked_add(days).ok_or("date")?;
    Ok(time::Date::from_julian_day(julian)?.to_string())
}

// Gloves (1, +ski-trip, in 3 days) with Snacks (6, under it), Chalet (2,
// +ski-trip, undated), Bills (3, overdue), Bins (4, +ski-trip, in 10
// days), Poles (5, +ski-trip, today, done).
pub async fn trip() -> Result<(Router, sqlx::SqlitePool), BoxError> {
    let pool = connect("sqlite::memory:").await?;
    let app = app_on(pool.clone()).await?;
    for (title, due) in [
        ("Gloves +ski-trip", Some(days_on(3)?)),
        ("Chalet +ski-trip", None),
        ("Bills", Some(days_on(-1)?)),
        ("Bins +ski-trip", Some(days_on(10)?)),
        ("Poles +ski-trip", Some(days_on(0)?)),
    ] {
        // A form's encoding: `+` as %2B first, then spaces as `+`.
        let title = title.replace('+', "%2B").replace(' ', "+");
        let form = format!("title={title}&due={}", due.unwrap_or_default());
        app.clone().oneshot(post("/todos", &form, false)?).await?;
    }
    app.clone()
        .oneshot(post("/todos/5/done", "done=on", false)?)
        .await?;
    crate::todos::insert_subtask(&pool, 1, "Snacks").await?;
    Ok((app, pool))
}

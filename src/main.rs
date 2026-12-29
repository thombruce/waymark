//! Waymark: todos that know where and when, on Sherwood.
//!
//!   cargo run    # serve on :3000 (and SSH on :2222)
//!
//! `$DATABASE_URL` picks the database file (default `sqlite:waymark.db`),
//! created and migrated on start. Places' addresses are located with
//! `$WAYMARK_GEOCODER_URL` (default OpenStreetMap's Nominatim), naming
//! `$WAYMARK_CONTACT` (an email or URL) in its User-Agent when set.

use std::str::FromStr;

use axum::Extension;
use axum::routing::{get, post};
use include_dir::{Dir, include_dir};
use sherwood::{Action, Site};
use sqlx::SqlitePool;
use sqlx::sqlite::SqliteConnectOptions;

mod calendar;
mod checklist;
mod dates;
mod edit;
mod geocode;
mod kinds;
mod map;
mod places;
mod repeat;
mod tags;
mod terminal;
mod todos;
mod views;

static CONTENT: Dir = include_dir!("$CARGO_MANIFEST_DIR/content");
// Served under /assets/: the stylesheet, the icon sprite, the drag-to-reorder
// script and SortableJS.
static ASSETS: Dir = include_dir!("$CARGO_MANIFEST_DIR/assets");

// ponytail: one list, no accounts. Anyone who can reach the server can edit
// it, so it's for running locally until accounts come.
// Without a geocoder, places aren't located (`places::locate` skips them).
fn site(pool: SqlitePool, geocoder: Option<geocode::Geocoder>) -> Site<SqlitePool> {
    Site::with_state(&CONTENT, pool)
        .layer(Extension(geocoder))
        .route("/todos", get(todos::show).post(todos::add))
        .route("/calendar", get(calendar::show))
        .route("/map", get(map::show))
        .route("/places", get(places::show).post(places::add))
        .route("/places/{id}", get(places::here))
        .route("/places/{id}/tick", post(places::tick))
        .route("/tags/{name}", get(tags::show).post(tags::add_todo))
        .route("/tags/{name}/tick", post(tags::tick))
        .route("/views", get(views::show).post(views::add))
        .route("/views/{id}", get(views::view))
        .route("/views/{id}/tick", post(views::tick))
        .route("/views/{id}/edit", get(views::edit).post(views::save))
        .route("/views/{id}/delete", post(views::delete))
        .route("/places/{id}/edit", get(places::edit).post(places::save))
        .route(
            "/places/{id}/locate",
            get(places::locate).post(places::pick),
        )
        .route("/places/{id}/delete", post(places::delete))
        .route("/kinds/{id}/edit", get(kinds::edit).post(kinds::save))
        .route("/kinds/{id}/delete", post(kinds::delete))
        .route("/todos/order", post(todos::order))
        .route("/todos/{id}/edit", get(edit::form).post(edit::save))
        .route("/todos/{id}/subtasks", post(todos::add_subtask))
        .route("/todos/{id}/done", post(todos::done))
        .route("/todos/{id}/delete", post(todos::delete))
        .route("/todos/{id}/up", post(todos::move_up))
        .route("/todos/{id}/down", post(todos::move_down))
        .nav("/todos", "Todos", 2)
        .nav("/calendar", "Calendar", 3)
        .nav("/places", "Places", 4)
        .nav("/map", "Map", 5)
        .nav("/views", "Views", 6)
        .screen("/calendar", |ctx| calendar::text(ctx.state))
        .screen("/map", |ctx| map::text(ctx.state))
        // Over SSH: the list as a screen, its writes as keys.
        .screen("/todos", |ctx| terminal::text(ctx.state))
        .action(
            "/todos",
            Action::new('a', "add", "New todo"),
            |ctx, input| terminal::add(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('s', "sub-task", "Number and title"),
            |ctx, input| terminal::subtask(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('d', "done/undo", "Number"),
            |ctx, input| terminal::done(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('w', "when", "Number and date"),
            |ctx, input| terminal::due(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('x', "delete", "Number"),
            |ctx, input| terminal::delete(ctx.state, input),
        )
        .action("/todos", Action::new('k', "up", "Number"), |ctx, input| {
            terminal::move_by(ctx.state, input, todos::Direction::Up)
        })
        .action(
            "/todos",
            Action::new('j', "down", "Number"),
            |ctx, input| terminal::move_by(ctx.state, input, todos::Direction::Down),
        )
        .assets(&ASSETS)
        .stylesheet("waymark.css")
        .htmx()
}

// Open the database, creating the file if needed, and bring it up to date.
async fn connect(url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(url)?.create_if_missing(true);
    let pool = SqlitePool::connect_with(options).await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite:waymark.db".into());
    // A geocoder that can't be built (say, no CA certificates in a slim
    // container) turns locating places off rather than stopping the app.
    // (Printed: the tracing subscriber starts in `serve`.)
    let geocoder = geocode::Geocoder::from_env()
        .inspect_err(|err| {
            // reqwest's own message ("builder error") hides the cause.
            let cause = std::error::Error::source(err).map(|cause| format!(": {cause}"));
            let cause = cause.unwrap_or_default();
            eprintln!("waymark: locating places is off: {err}{cause}");
        })
        .ok();
    site(connect(&url).await?, geocoder).serve().await?;
    Ok(())
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{connect, site};
    use axum::Router;
    use axum::body::Body;
    use axum::http::header::{CONTENT_TYPE, LOCATION};
    use axum::http::{HeaderValue, Request, StatusCode};
    use axum::response::Response;
    use tower::ServiceExt; // for `oneshot`

    type TestResult = Result<(), BoxError>;
    type BoxError = Box<dyn std::error::Error + Send + Sync>;

    // A fresh, migrated database per test: sqlx names each `sqlite::memory:`
    // uniquely, shared by the pool's connections.
    async fn test_app() -> Result<Router, BoxError> {
        app_on(connect("sqlite::memory:").await?).await
    }

    async fn app_on(pool: sqlx::SqlitePool) -> Result<Router, BoxError> {
        let site = site(pool, Some(geocoder().await?));
        Ok(site.router(&site.load()?))
    }

    // A stand-in geocoder on a local port, answering by the address:
    // "Kendal" one match, "Tesco" two, "broken" a 500, anything else none.
    async fn geocoder() -> Result<crate::geocode::Geocoder, BoxError> {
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
        Ok(crate::geocode::Geocoder::new(
            &url,
            None,
            std::time::Duration::ZERO,
        )?)
    }

    async fn body_string(res: Response) -> Result<String, BoxError> {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await?;
        Ok(String::from_utf8(bytes.to_vec())?)
    }

    fn get(uri: &str) -> Result<Request<Body>, axum::http::Error> {
        Request::builder().uri(uri).body(Body::empty())
    }

    // A same-origin form post, as a browser sends it; `htmx` adds what htmx
    // adds for a fragment request.
    fn post(uri: &str, form: &str, htmx: bool) -> Result<Request<Body>, axum::http::Error> {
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
    async fn titles(app: &Router) -> Result<Vec<String>, BoxError> {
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
            assert!(body.contains("Add a title."), "{body}");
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
            body.contains(r#"<label for="done-1">Milk</label>"#),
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
        let pool = connect("sqlite::memory:").await?;
        let app = app_on(pool.clone()).await?;
        app.clone()
            .oneshot(post("/todos", "title=Milk", false)?)
            .await?;
        sqlx::query("DROP TABLE todos").execute(&pool).await?;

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
                r#"<span id="due-1" data-due data-overdue><time datetime="2001-01-02">2 Jan 2001</time>, overdue</span>"#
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
            page.contains(
                r#"id="done-1" name="done" autocomplete="off" aria-describedby="due-1">"#
            ),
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
                r#"<span id="due-1" data-due><time datetime="2001-01-02">2 Jan 2001</time></span>"#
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
            page.contains(r#"<time datetime="2099-10-05">5</time><ul><li><a href="/todos/1/edit" title="Plant bulbs" data-done>Plant bulbs</a>"#),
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
        let first =
            body_string(app.clone().oneshot(get("/calendar?month=0001-01")?).await?).await?;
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
            form.contains(r#"<option value="">No place</option>"#),
            "{form}"
        );
        assert!(
            form.contains(r#"<optgroup label="Places"><option value="place:2">Home</option><option value="place:1">Tesco Kendal</option></optgroup>"#),
            "{form}"
        );
        let res = app
            .clone()
            .oneshot(post(
                "/todos/1/edit",
                "title=Milk&due=2099-10-01&place=place%3A1",
                false,
            )?)
            .await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
        assert!(
            list.contains(r#"<span id="place-1" data-place>at Tesco Kendal</span>"#),
            "{list}"
        );
        assert!(
            list.contains(r#"aria-describedby="place-1 due-1""#),
            "{list}"
        );
        let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
        assert!(
            form.contains(r#"<option value="place:1" selected>Tesco Kendal</option>"#),
            "{form}"
        );

        // A place that isn't in the list is refused.
        let res = app
            .clone()
            .oneshot(post(
                "/todos/1/edit",
                "title=Milk&due=&place=place%3A99",
                false,
            )?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let form = body_string(res).await?;
        assert!(form.contains("Pick a place from the list."), "{form}");
        assert!(
            form.contains(r#"<select id="place" name="place" autofocus aria-invalid="true""#),
            "{form}"
        );

        // The places page lists each with its address and todos.
        let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
        assert!(page.contains(r#"<a href="/places/1">Tesco Kendal</a> <span data-address>Sandes Ave, Kendal</span> <span data-unlocated>· Not found on the map; edit it to try again.</span><ul><li><a href="/todos/1/edit">Milk</a>"#), "{page}");
        assert!(
            page.contains(r#"<a href="/places/2">Home</a></li>"#),
            "{page}"
        );

        // A done todo says so in words there, not only struck through.
        app.clone()
            .oneshot(post("/todos/1/done", "done=on", false)?)
            .await?;
        let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
        assert!(page.contains("data-done>Milk</a> (done)</li>"), "{page}");

        // Renaming shows everywhere; deleting leaves the todo, placeless.
        app.clone()
            .oneshot(post("/places/1/edit", "name=Tesco&address=", false)?)
            .await?;
        let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
        assert!(list.contains(">at Tesco</span>"), "{list}");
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
        assert!(which.contains(r#"action="/places/2/locate""#), "{which}");
        let res = app
            .clone()
            .oneshot(post("/places/2/locate", "pick=54.32%2C-2.74", false)?)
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
            .oneshot(post("/places/2/locate", "pick=91%2C0", false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let res = app
            .clone()
            .oneshot(post("/places/99/locate", "pick=", false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let res = app.clone().oneshot(get("/places/99/locate")?).await?;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        app.clone()
            .oneshot(post("/places/2/locate", "pick=", false)?)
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
        let site = site(connect("sqlite::memory:").await?, None);
        let app = site.router(&site.load()?);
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
    async fn the_map_shows_a_days_todos_by_place() -> TestResult {
        let pool = connect("sqlite::memory:").await?;
        let app = app_on(pool.clone()).await?;
        let page = body_string(app.clone().oneshot(get("/map")?).await?).await?;
        assert!(page.contains("Nothing at a place this day."), "{page}");
        assert!(!page.contains(r#"id="map""#), "no pins, no map: {page}");

        let today = crate::dates::today();
        let tomorrow = today.next_day().ok_or("date")?;
        let overdue = today.previous_day().ok_or("date")?;
        sqlx::query(
            "INSERT INTO places (name, lat, lon) VALUES
                ('Home', 54.3, -2.8), ('Tesco', 54.32, -2.74), ('Dentist', 54.33, -2.75),
                ('Lost', NULL, NULL)",
        )
        .execute(&pool)
        .await?;
        for (title, due, place, done) in [
            ("Paint", None, 1, false),
            ("Milk", Some(today), 2, false),
            ("Bread", Some(overdue), 2, false),
            ("Eggs", Some(today), 2, true),
            ("Check-up", Some(tomorrow), 3, false),
            ("Wander", Some(today), 4, false),
        ] {
            sqlx::query(
                "INSERT INTO todos (title, due, place_id, done, position) VALUES (?, ?, ?, ?, 0)",
            )
            .bind(title)
            .bind(due.map(|d| d.to_string()))
            .bind(place)
            .bind(done)
            .execute(&pool)
            .await?;
        }

        // Today: the undated, today's and the overdue; not tomorrow's, the
        // done, or the unlocated place's.
        let page = body_string(app.clone().oneshot(get("/map")?).await?).await?;
        assert!(page.contains(r#"<li data-lat="54.3" data-lon="-2.8" data-when="any"><strong>Home</strong><ul><li><a href="/todos/1/edit">Paint</a> <span data-when="any">any time</span>"#), "{page}");
        assert!(
            page.contains(r#"data-when="overdue"><strong>Tesco</strong>"#),
            "{page}"
        );
        assert!(page.contains(r#"<span data-when="overdue">"#), "{page}");
        assert!(page.contains(">Milk</a>"), "{page}");
        for absent in ["Check-up", "Eggs", "Wander", "Lost"] {
            assert!(!page.contains(absent), "{absent}: {page}");
        }
        // The map spans every pin, any day; the slider today to tomorrow.
        assert!(
            page.contains(r#"data-bounds="54.3,-2.8,54.33,-2.74""#),
            "{page}"
        );
        assert!(page.contains(r#"max="1" value="0""#), "{page}");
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

        // A past day: its own todo, overdue now; the slider starts there.
        let res = app
            .clone()
            .oneshot(get(&format!("/map?day={overdue}"))?)
            .await?;
        let page = body_string(res).await?;
        assert!(page.contains(r#"<span data-when="overdue">"#), "{page}");
        assert!(
            page.contains(">Bread</a>") && !page.contains("Milk"),
            "{page}"
        );
        assert!(page.contains(r#"max="2" value="0""#), "{page}");
        // Today is marked on today's page, and never missing.
        let page = body_string(app.clone().oneshot(get("/map?day=nonsense")?).await?).await?;
        assert!(
            page.contains(r#"<a id="day-today" href="/map" aria-current="date">Today</a>"#),
            "{page}"
        );

        // A failed read answers in #map-day, so a step's swap shows it.
        pool.close().await;
        let res = app.oneshot(get("/map")?).await?;
        assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let page = body_string(res).await?;
        assert!(
            page.contains(r#"<div id="map-day"><p role="alert">"#),
            "{page}"
        );
        Ok(())
    }

    // "Pick up groceries" (1) with sub-tasks Milk (2) and Bread (3), then
    // "Post the letter" (4), added as a browser would without JS.
    async fn groceries() -> Result<Router, BoxError> {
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
    async fn sub_tasks_go_one_level_and_edit_with_their_parent() -> TestResult {
        let app = groceries().await?;
        // One level: a sub-task can't have sub-tasks; a blank title is refused.
        let res = app
            .clone()
            .oneshot(post("/todos/2/subtasks", "title=Oat", true)?)
            .await?;
        assert!(
            body_string(res)
                .await?
                .starts_with(r#"<section id="todos">"#)
        );
        assert_eq!(titles(&app).await?.len(), 4);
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
        assert!(page.contains(r#"<h2 id="subtasks-heading">Sub-tasks</h2><ul><li><a href="/todos/2/edit">Milk</a> (done)</li><li><a href="/todos/3/edit">Bread</a></li>"#), "{page}");
        let page = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
        assert!(
            page.contains(r#"A sub-task of <a href="/todos/1/edit">Pick up groceries</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<option value="">Same as Pick up groceries (no place)</option>"#),
            "{page}"
        );
        assert!(!page.contains("subtasks-heading"), "{page}");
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
        let pool = connect("sqlite::memory:").await?;
        let app = app_on(pool.clone()).await?;
        let today = crate::dates::today();
        let tomorrow = today.next_day().ok_or("date")?;
        sqlx::query("INSERT INTO places (name, lat, lon) VALUES ('Tesco', 54.32, -2.74)")
            .execute(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO todos (title, due, place_id, position) VALUES ('Groceries', ?, 1, 1)",
        )
        .bind(today.to_string())
        .execute(&pool)
        .await?;
        crate::todos::insert_subtask(&pool, 1, "Milk").await?;
        crate::todos::insert_subtask(&pool, 1, "Cake").await?;
        // Cake has a date of its own.
        sqlx::query("UPDATE todos SET due = ? WHERE id = 3")
            .bind(tomorrow.to_string())
            .execute(&pool)
            .await?;

        // "Same as" names the parent's place; saving it keeps none of its own.
        let page = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
        assert!(
            page.contains(r#"<option value="">Same as Groceries (Tesco)</option>"#),
            "{page}"
        );
        app.clone()
            .oneshot(post("/todos/2/edit", "title=Milk&due=&place=", false)?)
            .await?;
        let own: Option<i64> = sqlx::query_scalar("SELECT place_id FROM todos WHERE id = 2")
            .fetch_one(&pool)
            .await?;
        assert_eq!(own, None);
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
        sqlx::query("UPDATE todos SET due = ? WHERE id = 1")
            .bind(tomorrow.to_string())
            .execute(&pool)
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
        let pool = connect("sqlite::memory:").await?;
        let app = app_on(pool.clone()).await?;
        let today = crate::dates::today().to_string();
        for (title, due) in [
            ("Groceries", Some(today.as_str())),
            ("Post", Some(today.as_str())),
        ] {
            sqlx::query("INSERT INTO todos (title, due, position) VALUES (?, ?, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos))")
                .bind(title)
                .bind(due)
                .execute(&pool)
                .await?;
        }
        crate::todos::insert_subtask(&pool, 1, "Milk").await?;
        crate::todos::insert_subtask(&pool, 1, "Bread").await?;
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
            item.contains(
                r#"<datalist id="suggestions" hx-swap-oob="true"><option value="Oat milk">"#
            ),
            "{item}"
        );
        // As does the edit page, which has it too.
        let page = body_string(app.oneshot(get("/todos/1/edit")?).await?).await?;
        assert!(
            page.contains(r#"<datalist id="suggestions"><option value="Oat milk"></option><option value="MILK">"#),
            "{page}"
        );
        assert!(
            page.contains(r#"id="subtask" name="title" value="" required list="suggestions""#),
            "{page}"
        );
        Ok(())
    }

    // Places Tesco (1) and Co-op (2), Tesco a supermarket (kind 1).
    async fn kinded() -> Result<Router, BoxError> {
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
        assert!(page.contains(r#"<ul id="kinds"><li><a href="/kinds/2/edit">bakery</a> <span data-kind-places>Co-op</span></li><li><a href="/kinds/1/edit">supermarket</a> <span data-kind-places>Co-op, Tesco</span></li></ul>"#), "{page}");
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
            page.contains("supermarket</a> <span data-kind-places>Co-op</span>"),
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
        assert!(page.contains(r#"<ul id="kinds"><li><a href="/kinds/2/edit">baker</a> <span data-kind-places>Co-op</span></li></ul>"#), "{page}");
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
        assert!(form.contains(r#"<optgroup label="Kinds of place"><option value="kind:1">any supermarket</option></optgroup>"#), "{form}");
        // At a kind: the row says so, and its checkbox is described by it.
        let res = app
            .clone()
            .oneshot(post(
                "/todos/1/edit",
                "title=Milk&due=&place=kind%3A1",
                false,
            )?)
            .await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
        assert!(
            list.contains(r#"<span id="place-1" data-place>at any supermarket</span>"#),
            "{list}"
        );
        assert!(list.contains(r#"aria-describedby="place-1""#), "{list}");
        let form = body_string(app.clone().oneshot(get("/todos/1/edit")?).await?).await?;
        assert!(
            form.contains(r#"<option value="kind:1" selected>any supermarket</option>"#),
            "{form}"
        );
        // A kind or place not in the lists, or nonsense, is refused.
        for at in ["kind%3A99", "kind%3Ax", "shop%3A1", "1"] {
            let form = format!("title=Milk&due=&place={at}");
            let res = app
                .clone()
                .oneshot(post("/todos/1/edit", &form, false)?)
                .await?;
            assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY, "{at}");
        }
        // A place instead: the kind goes (one or the other, never both).
        app.clone()
            .oneshot(post(
                "/todos/1/edit",
                "title=Milk&due=&place=place%3A2",
                false,
            )?)
            .await?;
        let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
        assert!(list.contains(">at Co-op</span>"), "{list}");

        app.clone()
            .oneshot(post(
                "/todos/1/edit",
                "title=Groceries&due=&place=kind%3A1",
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
                "title=Groceries&due=&place=kind%3A1",
                false,
            )?)
            .await?;
        app.clone()
            .oneshot(post("/todos/1/subtasks", "title=Bread", false)?)
            .await?;
        let form = body_string(app.clone().oneshot(get("/todos/2/edit")?).await?).await?;
        assert!(
            form.contains(r#"<option value="">Same as Groceries (any supermarket)</option>"#),
            "{form}"
        );
        app.clone()
            .oneshot(post(
                "/todos/2/edit",
                "title=Bread&due=&place=place%3A2",
                false,
            )?)
            .await?;
        let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
        assert!(page.contains(">Bread (Groceries)</a>"), "{page}");

        // Its own kind overrides its parent's place: not listed at Tesco.
        app.clone()
            .oneshot(post(
                "/todos/1/edit",
                "title=Groceries&due=&place=place%3A1",
                false,
            )?)
            .await?;
        app.clone()
            .oneshot(post(
                "/todos/2/edit",
                "title=Bread&due=&place=kind%3A1",
                false,
            )?)
            .await?;
        let page = body_string(app.clone().oneshot(get("/places")?).await?).await?;
        assert!(
            page.contains(">Groceries</a>") && !page.contains("Bread"),
            "{page}"
        );
        app.clone()
            .oneshot(post(
                "/todos/1/edit",
                "title=Groceries&due=&place=kind%3A1",
                false,
            )?)
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn kinds_hold_through_a_refusal_and_never_join_a_place() -> TestResult {
        let pool = connect("sqlite::memory:").await?;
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

        // The database refuses a todo at both a place and a kind.
        crate::todos::insert(&pool, "Milk", None).await?;
        let both = sqlx::query("UPDATE todos SET place_id = 1, kind_id = 1 WHERE id = 1")
            .execute(&pool)
            .await;
        assert!(both.is_err(), "{both:?}");

        // On the map, a sub-task with a kind of its own isn't pinned at its
        // parent's place.
        sqlx::query("UPDATE places SET lat = 54.3, lon = -2.7 WHERE id = 1")
            .execute(&pool)
            .await?;
        sqlx::query("UPDATE todos SET title = 'Groceries', place_id = 1 WHERE id = 1")
            .execute(&pool)
            .await?;
        crate::todos::insert_subtask(&pool, 1, "Bread").await?;
        crate::todos::insert_subtask(&pool, 1, "Cake").await?;
        // (A bakery: Tesco isn't one, so it's at no pinned place.)
        sqlx::query("INSERT INTO kinds (name) VALUES ('bakery')")
            .execute(&pool)
            .await?;
        sqlx::query("UPDATE todos SET kind_id = 2 WHERE id = 3")
            .execute(&pool)
            .await?;
        let page = body_string(app.oneshot(get("/map")?).await?).await?;
        assert!(page.contains(">Bread (Groceries)</a>"), "{page}");
        assert!(!page.contains("Cake"), "{page}");
        Ok(())
    }

    // Located places Tesco (1) and Co-op (2), supermarkets (kind 1), and
    // Home (3); Co-op also a bakery (kind 2).
    async fn shops() -> Result<(Router, sqlx::SqlitePool), BoxError> {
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

    #[tokio::test]
    async fn a_kinds_todos_are_at_every_place_of_it_on_the_map() -> TestResult {
        let (app, pool) = shops().await?;
        crate::todos::insert(&pool, "Milk", None).await?;
        sqlx::query("UPDATE todos SET kind_id = 1")
            .execute(&pool)
            .await?;
        let page = body_string(app.oneshot(get("/map")?).await?).await?;
        // At both supermarkets, saying why; not at home.
        assert_eq!(page.matches(r#">Milk</a> <span data-when="any">any time</span> <span data-via>any supermarket</span>"#).count(), 2, "{page}");
        assert!(
            page.contains("<strong>Co-op</strong>") && page.contains("<strong>Tesco</strong>"),
            "{page}"
        );
        assert!(!page.contains("<strong>Home</strong>"), "{page}");
        let text = crate::map::text(pool).await?;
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

    // On shops(): Milk (1, any supermarket), Stamps (2, Tesco), Groceries
    // (3, Tesco) with Bread (5, its place) and Cake (6, a bakery), Chores
    // (4, Home) with Eggs (7, any supermarket).
    async fn stocked() -> Result<(Router, sqlx::SqlitePool), BoxError> {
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
    fn here_labels(page: &str) -> Vec<String> {
        page.split(r#"<label for="here-done-"#)
            .skip(1)
            .filter_map(|rest| rest.split_once('>'))
            .filter_map(|(_, rest)| rest.split("</label>").next())
            .map(str::to_owned)
            .collect()
    }

    #[tokio::test]
    async fn a_place_lists_everything_that_can_be_done_there() -> TestResult {
        let (app, _pool) = stocked().await?;
        let page = body_string(app.clone().oneshot(get("/places/1")?).await?).await?;
        assert!(
            page.contains("<h1>Tesco</h1>")
                && page.contains("<p data-kinds>Kinds: supermarket</p>"),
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
                r#"<label for="here-done-1">Milk</label> <span id="here-via-1" data-via>any supermarket</span>"#
            ),
            "{page}"
        );

        // Ticks are posted by the section, queued, and swap its contents; the
        // forms post without JS; a failure has a status line;
        // the checkbox is described by its kind (and date, when due); no
        // credit without an address.
        assert!(page.contains(r#"<section id="here" hx-post="/places/1/tick" hx-trigger="change" hx-target="this" hx-swap="innerHTML" hx-sync="this:queue all""#), "{page}");
        assert!(page.contains(r#"<form method="post" action="/places/1/tick"><input type="checkbox" id="here-done-1""#), "{page}");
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
        sqlx::query("DROP TABLE place_kinds").execute(&pool).await?;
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
    async fn repeating_todos_come_again_when_ticked() -> TestResult {
        let pool = connect("sqlite::memory:").await?;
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
        let form = format!(
            "title=Bins&due={today}&place=&repeat_from=due&repeat_every=1&repeat_unit=week"
        );
        let res = app
            .clone()
            .oneshot(post("/todos/1/edit", &form, false)?)
            .await?;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let list = body_string(app.clone().oneshot(get("/todos")?).await?).await?;
        assert!(
            list.contains(r#"<span id="repeat-1" data-repeat>↻ every week</span>"#),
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
        // The cursor on the next one's checkbox (the ticked one's is gone).
        assert!(
            list.contains(r#"id="done-2" name="done" autocomplete="off" autofocus"#),
            "{list}"
        );
        assert_eq!(titles(&app).await?, ["Bins"]);
        assert!(
            list.contains(&format!(r#"<time datetime="{next_week}">"#)),
            "{list}"
        );
        // A second tick of the same one makes no second copy.
        app.clone()
            .oneshot(post("/todos/1/done", "done=on", true)?)
            .await?;
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM todos")
            .fetch_one(&pool)
            .await?;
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
        let form = format!(
            "title=Bins&due={today}&place=&repeat_from=due&repeat_every=0&repeat_unit=week"
        );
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
        let half = sqlx::query("UPDATE todos SET repeat_from = NULL WHERE id = 2")
            .execute(&pool)
            .await;
        assert!(half.is_err(), "{half:?}");
        Ok(())
    }

    #[tokio::test]
    async fn after_done_repeats_carry_their_sub_tasks() -> TestResult {
        let app = groceries().await?;
        let today = crate::dates::today();
        let soon =
            time::Date::from_julian_day(today.to_julian_day().checked_add(3).ok_or("date")?)?;
        // Three days after done; one of its sub-tasks already ticked.
        app.clone()
            .oneshot(post("/todos/1/edit", "title=Pick+up+groceries&due=&place=&repeat_from=done&repeat_every=3&repeat_unit=day", false)?)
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
        // the done one and its sub-tasks are history.
        assert_eq!(
            titles(&app).await?,
            ["Pick up groceries", "Milk", "Bread", "Post the letter"]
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
    async fn a_places_checklist_shows_a_repeating_todos_next_not_its_history() -> TestResult {
        let (app, pool) = shops().await?;
        crate::todos::insert(&pool, "Stamps", None).await?;
        sqlx::query(
            "UPDATE todos SET place_id = 1, repeat_every = 1, repeat_unit = 'month', repeat_from = 'done'",
        )
        .execute(&pool)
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

    #[tokio::test]
    async fn history_stays_out_of_the_way() -> TestResult {
        let pool = connect("sqlite::memory:").await?;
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
        let open: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM todos WHERE series_id = 2 AND NOT done")
                .fetch_one(&pool)
                .await?;
        assert_eq!(open, 1);
        let refused = crate::terminal::done(pool.clone(), "2".to_owned()).await?;
        assert!(matches!(refused, sherwood::Outcome::Rejected(_)));

        // A repeating todo's sub-task left open stays with its history: off
        // the map and the calendar (whose history it still shows).
        sqlx::query("INSERT INTO places (name, lat, lon) VALUES ('Shop', 54.3, -2.7)")
            .execute(&pool)
            .await?;
        sqlx::query("UPDATE todos SET place_id = 1, repeat_from = 'done', due = NULL WHERE id = 4")
            .execute(&pool)
            .await?;
        crate::todos::insert_subtask(&pool, 4, "Milk").await?;
        // Dated today itself: on today's map and this month's calendar, but
        // for the filters.
        sqlx::query("UPDATE todos SET due = ? WHERE id = 5")
            .bind(today.to_string())
            .execute(&pool)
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
            calendar.contains(">S</a>") && !calendar.contains("/todos/5/edit"),
            "{calendar}"
        );
        Ok(())
    }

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
        assert!(list.contains(r#"<span data-tags><a href="/tags/budget">+budget</a> <a href="/tags/ski-trip">+ski-trip</a></span>"#), "{list}");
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
                r#"<a href="/tags/gear">+gear</a> <a href="/tags/ski-trip">+ski-trip</a></span>"#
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
        let pool = connect("sqlite::memory:").await?;
        let app = app_on(pool.clone()).await?;
        crate::terminal::add(pool.clone(), "Water the plants +home".to_owned()).await?;
        let form = "title=Water+the+plants&due=&place=&tags=home&repeat_from=done&repeat_every=1&repeat_unit=week";
        app.clone()
            .oneshot(post("/todos/1/edit", form, false)?)
            .await?;
        app.clone()
            .oneshot(post("/todos/1/done", "done=on", false)?)
            .await?;
        let text = crate::terminal::text(pool).await?;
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
        let pool = connect("sqlite::memory:").await?;
        let app = app_on(pool.clone()).await?;
        app.clone()
            .oneshot(post("/todos", "title=Gloves+%2Bski-trip", false)?)
            .await?;
        // Not a tag (no such one, or not a name): nothing made.
        for path in ["/tags/foo%20bar", "/tags/caf%C3%A9", "/tags/nope"] {
            let res = app.clone().oneshot(post(path, "title=Wax", false)?).await?;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
            let res = app
                .clone()
                .oneshot(post(&format!("{path}/tick"), "todo=1&done=on", false)?)
                .await?;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
        }
        let tags: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tags")
            .fetch_one(&pool)
            .await?;
        assert_eq!(tags, 1);
        let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM todos WHERE NOT done")
            .fetch_one(&pool)
            .await?;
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
            page.contains(
                r#"<div id="title-error" role="alert">Add a title as well as tags.</div>"#
            ),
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
        let refused = crate::terminal::add(pool.clone(), "+tags".to_owned()).await?;
        assert!(matches!(refused, sherwood::Outcome::Rejected(_)));
        app.clone()
            .oneshot(post("/todos", "title=Coffee+%2Bcaf%C3%A9", false)?)
            .await?;
        assert_eq!(titles(&app).await?, ["Gloves", "Coffee +café"]);
        // A sub-task over SSH takes its +tags too.
        crate::terminal::subtask(pool.clone(), "1 Wax +gear".to_owned()).await?;
        let page = body_string(app.oneshot(get("/tags/gear")?).await?).await?;
        assert_eq!(here_labels(&page), ["Wax (Gloves)"]);
        Ok(())
    }

    // Days from today, as stored.
    fn days_on(days: i32) -> Result<String, BoxError> {
        let today = crate::dates::today();
        let julian = today.to_julian_day().checked_add(days).ok_or("date")?;
        Ok(time::Date::from_julian_day(julian)?.to_string())
    }

    // Gloves (1, +ski-trip, in 3 days) with Snacks (6, under it), Chalet (2,
    // +ski-trip, undated), Bills (3, overdue), Bins (4, +ski-trip, in 10
    // days), Poles (5, +ski-trip, today, done).
    async fn trip() -> Result<(Router, sqlx::SqlitePool), BoxError> {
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
                "<span data-summary>+ski-trip · due within a week · done ones hidden</span>"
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
        assert!(page.contains(r#"<a href="/views/2">Now</a> <span data-summary>everything · due today or overdue · done ones last</span>"#), "{page}");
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
            form.contains(r#"value="ski-trip""#)
                && form.contains(r#"<option value="hide" selected>"#),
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
        sqlx::query("UPDATE todos SET done = 1, done_on = ? WHERE id = 3")
            .bind(days_on(-1)?)
            .execute(&pool)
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
            list.contains(
                r#"id="here-done-6" name="done" data-todo="6" autocomplete="off" autofocus"#
            ),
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
}

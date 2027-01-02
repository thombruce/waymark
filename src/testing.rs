// Test helpers shared by the features' router tests: an app on a fresh
// database, requests as a browser sends them, and fixtures.
use std::sync::atomic::{AtomicUsize, Ordering};

use sqlx::postgres::PgConnectOptions;
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use tokio::sync::OnceCell;

use crate::db::{self, Pool};
use crate::places::geocode::Geocoder;
use crate::site;
use axum::Router;
use axum::body::Body;
use axum::http::header::{COOKIE, LOCATION};
use axum::http::{HeaderValue, Request, StatusCode};
use tower::ServiceExt; // for `oneshot`

pub type TestResult = Result<(), BoxError>;

pub use sherwood::testing::{BoxError, body_string, get};

// A fresh, migrated database per test, as a schema of its own in one test
// database (`waymark_test`, on the server `$DATABASE_URL` names): the
// pool's connections put the schema first on their search path, so the
// same queries reach it. Schemas are cheap to make and drop where
// databases aren't (a second or so each, to drop), so tests run in
// parallel, each on its own data and ids from 1.
// Named for their run, `test_{start}_{pid}_{n}` (when it started, in unix
// seconds), so runs at once (two worktrees, cargo-nextest's process per
// test) never share one. A run drops those over an hour old (a finished
// or killed run's; the old `test_{n}` too), never another's going on.
// ponytail: a run lasting over an hour would lose its schemas to another
// starting then; a longer cutoff if tests ever take that long.
pub async fn database() -> Result<Pool, BoxError> {
    static SETUP: OnceCell<(PgConnectOptions, String)> = OnceCell::const_new();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let (test_db, run) = SETUP
        .get_or_try_init(|| async {
            let url = std::env::var("DATABASE_URL")
                .map_err(|_| "set DATABASE_URL to a Postgres database (see the README)")?;
            let server: PgConnectOptions = url.parse()?;
            let mut admin = PgConnection::connect_with(&server).await?;
            let exists: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pg_database WHERE datname = 'waymark_test'",
            )
            .fetch_one(&mut admin)
            .await?;
            if exists == 0 {
                sqlx::raw_sql("CREATE DATABASE waymark_test")
                    .execute(&mut admin)
                    .await?;
            }
            let test_db = server.database("waymark_test");
            let mut conn = PgConnection::connect_with(&test_db).await?;
            // Every schema falls back to `public`, so a table there (the
            // database migrated by hand) is found whenever a test's own is
            // missing, failing tests in ways that don't say why.
            let tables: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM pg_tables WHERE schemaname = 'public'")
                    .fetch_one(&mut conn)
                    .await?;
            if tables > 0 {
                return Err(format!(
                    "waymark_test's public schema has tables ({tables}); tests make their own \
                     schemas and must never find these. Migrated by hand? Empty it: psql \
                     -d waymark_test -c 'DROP SCHEMA public CASCADE; CREATE SCHEMA public'"
                )
                .into());
            }
            // citext in public, so every schema sees it (the migration's
            // CREATE EXTENSION IF NOT EXISTS then does nothing).
            sqlx::raw_sql("CREATE EXTENSION IF NOT EXISTS citext SCHEMA public")
                .execute(&mut conn)
                .await?;
            let start = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            let run = format!("test_{start}_{}", std::process::id());
            // Quoted by Postgres (`%I`), whatever the names are. Over an
            // hour old by the start in the name (the old `test_{n}`'s
            // small number reads as long ago; another name is NULL, so
            // never). `IF EXISTS`: two runs starting together list the same
            // ones, and the second to drop one mustn't fail.
            let drops: Vec<String> = sqlx::query_scalar(
                "SELECT format('DROP SCHEMA IF EXISTS %I CASCADE', nspname) FROM pg_namespace
                 WHERE substring(nspname from '^test_([0-9]+)(_|$)')::numeric
                     < $1::bigint - 3600",
            )
            .bind(i64::try_from(start)?)
            .fetch_all(&mut conn)
            .await?;
            for drop in drops {
                sqlx::raw_sql(AssertSqlSafe(drop))
                    .execute(&mut conn)
                    .await?;
            }
            Ok::<_, BoxError>((test_db, run))
        })
        .await?;
    let schema = format!("{run}_{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let mut conn = PgConnection::connect_with(test_db).await?;
    sqlx::raw_sql(AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&mut conn)
        .await?;
    let options = test_db
        .clone()
        .options([("search_path", format!("{schema},public"))]);
    let pool = db::connect_with(options).await?;
    sqlx::migrate!().run(&pool).await?;
    // Every test database has ada (`ADA`, id 1), whose data tests make.
    add_account(&pool, "ada").await?;
    Ok(pool)
}

// Run fixture SQL (statements separated by `;`). The tests' own text, so
// safe to run as given.
pub async fn exec(pool: &Pool, sql: &str) -> Result<(), BoxError> {
    sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
        .execute(pool)
        .await?;
    Ok(())
}

// A count, by a query like "SELECT COUNT(*) FROM places".
pub async fn count(pool: &Pool, query: &str) -> Result<i64, BoxError> {
    Ok(sqlx::query_scalar(AssertSqlSafe(query.to_owned()))
        .fetch_one(pool)
        .await?)
}

pub async fn test_app() -> Result<Router, BoxError> {
    app_on(database().await?).await
}

// The app on `pool`, signed in as a test account (every request carries its
// session cookie).
pub async fn app_on(pool: Pool) -> Result<Router, BoxError> {
    let geocoder = geocoder().await?;
    app_with(pool, Some(geocoder)).await
}

pub async fn app_with(pool: Pool, geocoder: Option<Geocoder>) -> Result<Router, BoxError> {
    app_as(pool, geocoder, "ada").await
}

// The app on `pool`, signed in as `name` (made, unless it's ada).
pub async fn app_as(
    pool: Pool,
    geocoder: Option<Geocoder>,
    name: &str,
) -> Result<Router, BoxError> {
    let app = signed_out(pool.clone(), geocoder).await?;
    let cookie = sign_in(&app, &pool, name).await?;
    Ok(app.layer(axum::middleware::map_request(
        move |mut req: Request<Body>| {
            let cookie = cookie.clone();
            async move {
                req.headers_mut().insert(COOKIE, cookie);
                req
            }
        },
    )))
}

// The app on `pool`, signed out.
pub async fn signed_out(pool: Pool, geocoder: Option<Geocoder>) -> Result<Router, BoxError> {
    let sessions = crate::accounts::session_store(&pool).await?;
    let site = site(pool, geocoder, sessions, true);
    Ok(site.router(&site.load()?))
}

// The account every test database starts with (`database`), which the
// signed-in apps (`app_on`, `app_with`) are signed in as.
pub const ADA: crate::accounts::Owner = crate::accounts::Owner::for_tests(1);

// The test accounts' password, hashed once (argon2 takes a while).
pub const PASSWORD: &str = "correct horse";
pub static PASSWORD_HASH: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| password_auth::generate_hash(PASSWORD));

// What an SSH visitor's screens and actions get (Sherwood's
// `screen_context`): signed in by their key as account `name`, or no one.
pub async fn ssh(
    pool: &Pool,
    name: Option<&str>,
) -> Result<sherwood::ScreenContext<Pool>, BoxError> {
    use sherwood::accounts::Store;
    let account = match name {
        Some(name) => Some(
            crate::accounts::Db(pool.clone())
                .by_name(name)
                .await?
                .ok_or("no such account")?,
        ),
        None => None,
    };
    ssh_for(pool, account).await
}

// The same, signed in as `account` itself (one a key found, say).
pub async fn ssh_for<A: sherwood::accounts::Account>(
    pool: &Pool,
    account: Option<A>,
) -> Result<sherwood::ScreenContext<Pool>, BoxError> {
    let content = loaded(pool).await?.load()?;
    Ok(sherwood::testing::screen_context(
        pool.clone(),
        content,
        account,
    ))
}

// The site on `pool`, as `serve` would run it (for Sherwood's
// `testing::screen` and `act`, which run what it registered).
pub async fn loaded(pool: &Pool) -> Result<sherwood::Site<Pool>, BoxError> {
    let sessions = crate::accounts::session_store(pool).await?;
    Ok(site(pool.clone(), None, sessions, true))
}

// A test account `name`, with the test password: its owner.
pub async fn add_account(pool: &Pool, name: &str) -> Result<crate::accounts::Owner, BoxError> {
    use sherwood::accounts::{Inserted, Store};
    let made = Store::insert(&crate::accounts::Db(pool.clone()), name, &PASSWORD_HASH).await?;
    let Inserted::Made(user) = made else {
        return Err(format!("{name} is taken").into());
    };
    Ok(crate::accounts::Owner::for_tests(user.id))
}

// An account `name` on `pool` (made, unless it's ada, who's always there),
// logged in through Sherwood's form: its session cookie.
pub async fn sign_in(app: &Router, pool: &Pool, name: &str) -> Result<HeaderValue, BoxError> {
    if name != "ada" {
        add_account(pool, name).await?;
    }
    sherwood::testing::sign_in(app, name, PASSWORD).await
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

// A same-origin form post, as a browser sends it; `htmx` as htmx sends it
// for a fragment.
pub fn post(uri: &str, form: &str, htmx: bool) -> Result<Request<Body>, axum::http::Error> {
    let req = sherwood::testing::post(uri, form)?;
    Ok(if htmx {
        sherwood::testing::htmx(req)
    } else {
        req
    })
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
        .map(unstruck)
        .collect())
}

// A title as shown, a done one's `<s>` taken off.
fn unstruck(title: &str) -> String {
    title.replace("<s>", "").replace("</s>", "")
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
pub async fn shops() -> Result<(Router, Pool), BoxError> {
    let pool = database().await?;
    exec(
        &pool,
        "INSERT INTO places (user_id, name, lat, lon) VALUES
            (1, 'Tesco', 54.32, -2.74), (1, 'Co-op', 54.33, -2.75), (1, 'Home', 54.30, -2.80);
         INSERT INTO kinds (user_id, name) VALUES (1, 'supermarket'), (1, 'bakery');
         INSERT INTO place_kinds (user_id, place_id, kind_id) VALUES (1, 1, 1), (1, 2, 1), (1, 2, 2);",
    )
    .await?;
    Ok((app_on(pool.clone()).await?, pool))
}

// On shops(): Milk (1, any supermarket), Stamps (2, Tesco), Groceries
// (3, Tesco) with Bread (5, its place) and Cake (6, a bakery), Chores
// (4, Home) with Eggs (7, any supermarket).
pub async fn stocked() -> Result<(Router, Pool), BoxError> {
    let (app, pool) = shops().await?;
    for title in ["Milk", "Stamps", "Groceries", "Chores"] {
        crate::todos::insert(&pool, crate::testing::ADA, title, None).await?;
    }
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 3, "Bread").await?; // 5: Groceries' place
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 3, "Cake").await?; // 6: a bakery
    crate::todos::insert_subtask(&pool, crate::testing::ADA, 4, "Eggs").await?; // 7: any supermarket
    exec(
        &pool,
        "INSERT INTO todo_kinds (user_id, todo_id, kind_id) VALUES (1, 1, 1), (1, 7, 1), (1, 6, 2);
         INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 2, 1), (1, 3, 1), (1, 4, 3);",
    )
    .await?;
    Ok((app, pool))
}

// A place page's checklist titles, in order.
pub fn here_labels(page: &str) -> Vec<String> {
    page.split(r#"<label for="here-done-"#)
        .skip(1)
        .filter_map(|rest| rest.split_once('>'))
        .filter_map(|(_, rest)| rest.split("</label>").next())
        .map(unstruck)
        .collect()
}

// Every row an account owns, in every owned table, as text: to compare
// before and after something that mustn't touch them.
pub async fn snapshot(pool: &Pool, user: i64) -> Result<String, BoxError> {
    let mut all = Vec::new();
    for table in ["todos", "places", "kinds", "events", "place_kinds"] {
        let rows: Option<String> = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT jsonb_agg(to_jsonb(x) ORDER BY to_jsonb(x)::text)::text
             FROM {table} x WHERE user_id = {user}"
        )))
        .fetch_one(pool)
        .await?;
        all.push(format!("{table}: {}", rows.unwrap_or_default()));
    }
    Ok(all.join("\n"))
}

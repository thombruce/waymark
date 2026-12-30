//! Waymark: todos that know where and when, on Sherwood.
//!
//!   cargo run    # serve on :3000 (and SSH on :2222)
//!   cargo run -- add-user NAME    # an account (the password on stdin)
//!
//! `$DATABASE_URL` names the Postgres database (see the README), migrated
//! on start. Places' addresses are located with `$WAYMARK_GEOCODER_URL` (default OpenStreetMap's Nominatim), naming
//! `$WAYMARK_CONTACT` (an email or URL) in its User-Agent when set.

use axum::Extension;
use axum::routing::{MethodRouter, get, post};
use axum_login::AuthManagerLayerBuilder;
use include_dir::{Dir, include_dir};
use sherwood::{Action, Site};
use tower_sessions::cookie::SameSite;
use tower_sessions::cookie::time::Duration;
use tower_sessions::{ExpiredDeletion, Expiry, SessionManagerLayer};
use tower_sessions_sqlx_store::PostgresStore;

use crate::db::Pool;

mod accounts;
mod calendar;
mod checklist;
mod dates;
mod db;
mod form;
mod map;
mod pages;
mod places;
mod tags;
mod todos;
mod views;

static CONTENT: Dir = include_dir!("$CARGO_MANIFEST_DIR/content");
// Served under /assets/: the stylesheet, the icon sprite, the drag-to-reorder
// script and SortableJS.
static ASSETS: Dir = include_dir!("$CARGO_MANIFEST_DIR/assets");

// Waymark's routes need a signed-in account (`private`); its content pages,
// /login and /logout don't. Sessions are cookies backed by `sessions` (the
// database), kept for 30 days of inactivity.
// ponytail: one list, shared by every account, until each owns its data.
// ponytail: with the database down, the session layer answers first, a
// bare 500, before any page can say "can't reach its database"; a layer
// mapping that to the message if an outage ever needs a kinder page.
// Without a geocoder, places aren't located (`places::locate` skips them).
fn site(
    pool: Pool,
    geocoder: Option<places::geocode::Geocoder>,
    sessions: PostgresStore,
) -> Site<Pool> {
    // Lax, not the default Strict: a link here from elsewhere arrives signed
    // in. Cross-site posts stay refused, by the browser (Lax cookies aren't
    // sent on them) and by Sherwood. Secure: HTTPS only, which browsers
    // count localhost as.
    let sessions = SessionManagerLayer::new(sessions)
        .with_same_site(SameSite::Lax)
        .with_secure(true)
        .with_expiry(Expiry::OnInactivity(Duration::days(30)));
    let auth = AuthManagerLayerBuilder::new(accounts::Backend::new(pool.clone()), sessions).build();
    Site::with_state(&CONTENT, pool)
        .layer(Extension(geocoder))
        .route("/login", get(accounts::login_form).post(accounts::login))
        .route("/logout", post(accounts::logout))
        // Attempts at a password: 5 a minute per client.
        .rate_limit("/login", 5)
        .frame(accounts::nav)
        .route("/todos", private(get(todos::show).post(todos::add)))
        .route("/calendar", private(get(calendar::show)))
        .route("/map", private(get(map::show)))
        .route("/places", private(get(places::show).post(places::add)))
        .route("/places/{id}", private(get(places::here)))
        .route("/places/{id}/tick", private(post(places::tick)))
        .route(
            "/tags/{name}",
            private(get(tags::show).post(tags::add_todo)),
        )
        .route("/tags/{name}/tick", private(post(tags::tick)))
        .route("/views", private(get(views::show).post(views::add)))
        .route("/views/{id}", private(get(views::view)))
        .route("/views/{id}/tick", private(post(views::tick)))
        .route(
            "/views/{id}/edit",
            private(get(views::edit).post(views::save)),
        )
        .route("/views/{id}/delete", private(post(views::delete)))
        .route(
            "/places/{id}/edit",
            private(get(places::edit).post(places::save)),
        )
        .route(
            "/places/{id}/locate",
            private(get(places::locate).post(places::pick)),
        )
        .route("/places/{id}/delete", private(post(places::delete)))
        .route(
            "/kinds/{id}/edit",
            private(get(places::kinds::edit).post(places::kinds::save)),
        )
        .route("/kinds/{id}/delete", private(post(places::kinds::delete)))
        .route("/todos/order", private(post(todos::order)))
        .route(
            "/todos/{id}/edit",
            private(get(todos::edit::form).post(todos::edit::save)),
        )
        .route("/todos/{id}/subtasks", private(post(todos::add_subtask)))
        .route("/todos/{id}/done", private(post(todos::done)))
        .route("/todos/{id}/delete", private(post(todos::delete)))
        .route("/todos/{id}/up", private(post(todos::move_up)))
        .route("/todos/{id}/down", private(post(todos::move_down)))
        .nav("/todos", "Todos", 2)
        .nav("/calendar", "Calendar", 3)
        .nav("/places", "Places", 4)
        .nav("/map", "Map", 5)
        .nav("/views", "Views", 6)
        .screen("/calendar", |ctx| calendar::text(ctx.state))
        .screen("/map", |ctx| map::ssh::text(ctx.state))
        // Over SSH: the list as a screen, its writes as keys.
        .screen("/todos", |ctx| todos::ssh::text(ctx.state))
        .action(
            "/todos",
            Action::new('a', "add", "New todo"),
            |ctx, input| todos::ssh::add(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('s', "sub-task", "Number and title"),
            |ctx, input| todos::ssh::subtask(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('d', "done/undo", "Number"),
            |ctx, input| todos::ssh::done(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('w', "when", "Number and date"),
            |ctx, input| todos::ssh::due(ctx.state, input),
        )
        .action(
            "/todos",
            Action::new('x', "delete", "Number"),
            |ctx, input| todos::ssh::delete(ctx.state, input),
        )
        .action("/todos", Action::new('k', "up", "Number"), |ctx, input| {
            todos::ssh::move_by(ctx.state, input, todos::Direction::Up)
        })
        .action(
            "/todos",
            Action::new('j', "down", "Number"),
            |ctx, input| todos::ssh::move_by(ctx.state, input, todos::Direction::Down),
        )
        .assets(&ASSETS)
        .stylesheet("waymark.css")
        .htmx()
        .layer(auth)
}

// A route for the signed in (`accounts::require_user`).
fn private(route: MethodRouter<Pool>) -> MethodRouter<Pool> {
    route.layer(axum::middleware::from_fn(accounts::require_user))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let url = std::env::var("DATABASE_URL")
        .map_err(|_| "set DATABASE_URL to a Postgres database (see the README)")?;
    // A geocoder that can't be built (say, no CA certificates in a slim
    // container) turns locating places off rather than stopping the app.
    // (Printed: the tracing subscriber starts in `serve`.)
    let geocoder = places::geocode::Geocoder::from_env()
        .inspect_err(|err| {
            // reqwest's own message ("builder error") hides the cause.
            let cause = std::error::Error::source(err).map(|cause| format!(": {cause}"));
            let cause = cause.unwrap_or_default();
            eprintln!("waymark: locating places is off: {err}{cause}");
        })
        .ok();
    let pool = db::connect(&url).await?;
    // `waymark add-user NAME` / `set-password NAME`: sign-up is closed.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [command, name] = args.as_slice() {
        let mut password = String::new();
        std::io::stdin().read_line(&mut password)?;
        let password = password.trim_end_matches(['\n', '\r']);
        let said = accounts::cli::run(&pool, command, name, password).await?;
        println!("{said}");
        return Ok(());
    }
    if !args.is_empty() {
        return Err(accounts::cli::USAGE.into());
    }
    // Sessions past their expiry, swept hourly.
    let sessions = accounts::session_store(&pool).await?;
    tokio::spawn(
        sessions
            .clone()
            .continuously_delete_expired(tokio::time::Duration::from_hours(1)),
    );
    site(pool, geocoder, sessions).serve().await?;
    Ok(())
}

#[cfg(test)]
mod testing;

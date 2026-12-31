//! Waymark: todos that know where and when, on Sherwood.
//!
//!   cargo run    # serve on :3000 (and SSH on :2222)
//!   cargo run -- add-user NAME    # an account (the password on stdin)
//!
//! `$DATABASE_URL` names the Postgres database (see the README), migrated
//! on start. Places' addresses are located with `$WAYMARK_GEOCODER_URL` (default OpenStreetMap's Nominatim), naming
//! `$WAYMARK_CONTACT` (an email or URL) in its User-Agent when set.

use axum::Extension;
use axum::routing::{get, post};
use include_dir::{Dir, include_dir};
use sherwood::accounts::{Accounts, cli, signed_in};
use sherwood::{Action, Site};
use tower_sessions_sqlx_store::PostgresStore;

use crate::db::Pool;

mod accounts;
mod board;
mod calendar;
mod checklist;
mod dates;
mod db;
mod events;
mod form;
mod map;
mod pages;
mod places;
mod tags;
mod todos;
mod views;

static CONTENT: Dir = include_dir!("$CARGO_MANIFEST_DIR/content");
// Served under /assets/: the stylesheet, the icon sprite, the drag-to-reorder
// and board scripts, and SortableJS.
static ASSETS: Dir = include_dir!("$CARGO_MANIFEST_DIR/assets");

// Waymark's routes need a signed-in account (`signed_in`); its content
// pages don't. Accounts are Sherwood's, over Waymark's tables (`Db`):
// /login, /logout, the sessions, the nav's account line, /keys, and SSH
// signed in by a linked key. Without a geocoder, places aren't located
// (`places::locate` skips them).
fn site(
    pool: Pool,
    geocoder: Option<places::geocode::Geocoder>,
    sessions: PostgresStore,
) -> Site<Pool> {
    let db = accounts::Db(pool.clone());
    let site = Site::with_state(&CONTENT, pool)
        .layer(Extension(geocoder))
        .accounts(Accounts::new(db.clone(), sessions).home("/todos"))
        .ssh_keys(db)
        .route("/todos", signed_in(get(todos::show).post(todos::add)))
        .route("/calendar", signed_in(get(calendar::show)))
        .route("/map", signed_in(get(map::show)))
        .route("/places", signed_in(get(places::show).post(places::add)))
        .route("/places/{id}", signed_in(get(places::here)))
        .route("/places/{id}/tick", signed_in(post(places::tick)))
        .route(
            "/tags/{name}",
            signed_in(get(tags::show).post(tags::add_todo)),
        )
        .route("/tags/{name}/tick", signed_in(post(tags::tick)))
        .route("/views", signed_in(get(views::show).post(views::add)))
        .route("/views/{id}", signed_in(get(views::view)))
        .route("/views/{id}/tick", signed_in(post(views::tick)))
        .route(
            "/views/{id}/edit",
            signed_in(get(views::edit).post(views::save)),
        )
        .route("/views/{id}/delete", signed_in(post(views::delete)))
        .route(
            "/places/{id}/edit",
            signed_in(get(places::edit).post(places::save)),
        )
        .route(
            "/places/{id}/locate",
            signed_in(get(places::locate).post(places::pick)),
        )
        .route("/places/{id}/delete", signed_in(post(places::delete)))
        .route(
            "/kinds/{id}/edit",
            signed_in(get(places::kinds::edit).post(places::kinds::save)),
        )
        .route("/kinds/{id}/delete", signed_in(post(places::kinds::delete)))
        .route("/todos/order", signed_in(post(todos::order)))
        .route("/events", signed_in(get(events::show).post(events::add)))
        .route("/events/{id}", signed_in(get(events::here)))
        .route(
            "/events/{id}/edit",
            signed_in(get(events::edit).post(events::save)),
        )
        .route("/events/{id}/delete", signed_in(post(events::delete)))
        .route("/board", signed_in(get(board::show)))
        .route("/board/{id}/move", signed_in(post(board::move_to)))
        .route(
            "/todos/{id}/edit",
            signed_in(get(todos::edit::form).post(todos::edit::save)),
        )
        .route("/todos/{id}/subtasks", signed_in(post(todos::add_subtask)))
        .route("/todos/{id}/done", signed_in(post(todos::done)))
        .route("/todos/{id}/delete", signed_in(post(todos::delete)))
        .route("/todos/{id}/up", signed_in(post(todos::move_up)))
        .route("/todos/{id}/down", signed_in(post(todos::move_down)))
        .nav("/todos", "Todos", 2)
        .nav("/calendar", "Calendar", 3)
        .nav("/events", "Events", 4)
        .nav("/places", "Places", 5)
        .nav("/map", "Map", 6)
        .nav("/views", "Views", 7)
        .nav("/board", "Board", 8);
    terminal(site)
        .assets(&ASSETS)
        .stylesheet("waymark.css")
        .htmx()
}

// Over SSH: the calendar, the map, and the list as a screen, its writes
// as keys (each for the signed in, by a linked key: each function takes
// the visitor's account by `accounts::ssh_owner`).
fn terminal(site: Site<Pool>) -> Site<Pool> {
    site.screen("/calendar", calendar::text)
        .screen("/map", map::ssh::text)
        .screen("/todos", todos::ssh::text)
        .action(
            "/todos",
            Action::new('a', "add", "New todo").signed_in(),
            todos::ssh::add,
        )
        .action(
            "/todos",
            Action::new('s', "sub-task", "Number and title").signed_in(),
            todos::ssh::subtask,
        )
        .action(
            "/todos",
            Action::new('d', "done/undo", "Number").signed_in(),
            todos::ssh::done,
        )
        .action(
            "/todos",
            Action::new('w', "when", "Number and date").signed_in(),
            todos::ssh::due,
        )
        .action(
            "/todos",
            Action::new('x', "delete", "Number").signed_in(),
            todos::ssh::delete,
        )
        .action(
            "/todos",
            Action::new('k', "up", "Number").signed_in(),
            |ctx, input| todos::ssh::move_by(ctx, input, todos::Direction::Up),
        )
        .action(
            "/todos",
            Action::new('j', "down", "Number").signed_in(),
            |ctx, input| todos::ssh::move_by(ctx, input, todos::Direction::Down),
        )
}

// Sherwood's commands, under Waymark's name.
const USAGE: &str = "usage: waymark [add-user NAME | set-password NAME] (the password on stdin)";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let url = std::env::var("DATABASE_URL")
        .map_err(|_| "set DATABASE_URL to a Postgres database (see the README)")?;
    // `waymark add-user NAME` / `set-password NAME`: sign-up is closed.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match args.as_slice() {
        [] => None,
        [command, name] if cli::COMMANDS.contains(&command.as_str()) => Some((command, name)),
        _ => return Err(USAGE.into()),
    };
    let pool = db::connect(&url).await?;
    if let Some((command, name)) = command {
        let mut password = String::new();
        std::io::stdin().read_line(&mut password)?;
        let password = password.trim_end_matches(['\n', '\r']);
        let said = cli::run(&accounts::Db(pool), command, name, password).await?;
        println!("{said}");
        return Ok(());
    }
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
    // Swept of expired sessions hourly by Sherwood.
    let sessions = accounts::session_store(&pool).await?;
    site(pool, geocoder, sessions).serve().await?;
    Ok(())
}

#[cfg(test)]
mod testing;

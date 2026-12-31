//! Waymark: todos that know where and when, on Sherwood.
//!
//!   cargo run    # serve on :3000 (and SSH on :2222)
//!   cargo run -- add-user NAME    # an account (the password on stdin)
//!
//! `$DATABASE_URL` names the Postgres database (see the README), migrated
//! on start. Places' addresses are located with `$WAYMARK_GEOCODER_URL` (default OpenStreetMap's Nominatim), naming
//! `$WAYMARK_CONTACT` (an email or URL) in its User-Agent when set.

use axum::Extension;
use include_dir::{Dir, include_dir};
use sherwood::Site;
use sherwood::accounts::{Accounts, cli};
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
// (locating skips them). Each feature mounts itself, in nav order (keep
// the weights in step): its routes,
// its nav entry (the weights give the nav's order), and its screen and
// keys over SSH.
fn site(
    pool: Pool,
    geocoder: Option<places::geocode::Geocoder>,
    sessions: PostgresStore,
) -> Site<Pool> {
    let db = accounts::Db(pool.clone());
    let site = Site::with_state(&CONTENT, pool)
        .layer(Extension(geocoder))
        .accounts(Accounts::new(db.clone(), sessions).home("/todos"))
        .ssh_keys(db);
    let site = todos::mount(site);
    let site = calendar::mount(site);
    let site = events::mount(site);
    let site = places::mount(site);
    let site = map::mount(site);
    let site = views::mount(site);
    let site = board::mount(site);
    let site = tags::mount(site);
    site.assets(&ASSETS).stylesheet("waymark.css").htmx()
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

//! Waymark: todos that know where and when, on Sherwood.
//!
//!   cargo run    # serve on :3000 (and SSH on :2222)
//!   cargo run -- add-user NAME    # an account (its password prompted for, or on stdin)
//!   cargo run -- help             # Sherwood's commands: add-user, set-password, migrate
//!
//! `$DATABASE_URL` names the Postgres database (see the README), migrated
//! by Sherwood on start and before a command. `$WAYMARK_LINK_KEYS=1`
//! offers linking SSH keys to accounts (`/keys`); off unless set,
//! as no live site may offer it until guessing link codes is acted on
//! (thombruce/sherwood#59), so SSH is anonymous there. Places' addresses are located with `$WAYMARK_GEOCODER_URL` (default OpenStreetMap's Nominatim), naming
//! `$WAYMARK_CONTACT` (an email or URL) in its User-Agent when set.

use axum::Extension;
use include_dir::{Dir, include_dir};
use sherwood::Site;
use sherwood::accounts::Accounts;
use tower_sessions_sqlx_store::PostgresStore;

use crate::db::Pool;

mod accounts;
mod board;
mod calendar;
mod checklist;
mod dates;
mod db;
mod events;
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
// /login, /logout, the sessions, the nav's account line, the account
// commands (`add-user`,
// `set-password`; sign-up is closed), and with `link_keys` only, /keys and
// SSH signed in by a linked key. Sherwood runs the migrations (and
// `waymark migrate`). Without a geocoder, places aren't located
// (locating skips them). Each feature mounts itself: its routes and its nav
// entry (the order they're mounted in is the nav's); its screen and keys
// over SSH are its `terminal`, with linked keys only.
fn site(
    pool: Pool,
    geocoder: Option<places::geocode::Geocoder>,
    sessions: PostgresStore,
    link_keys: bool,
) -> Site<Pool> {
    let db = accounts::Db(pool.clone());
    let site = Site::with_state(&CONTENT, pool.clone())
        .migrations(sqlx::migrate!(), pool)
        .layer(Extension(geocoder))
        .accounts(Accounts::new(db.clone(), sessions).home("/todos"));
    let site = todos::mount(site);
    let site = calendar::mount(site);
    let site = events::mount(site);
    let site = places::mount(site);
    let site = map::mount(site);
    let site = views::mount(site);
    let site = board::mount(site);
    let site = tags::mount(site);
    // Over SSH, signed in by a linked key: the list, the calendar and the
    // map as screens (anonymous, content pages only).
    let site = if link_keys {
        let site = site.ssh_keys(db);
        let site = todos::terminal(site);
        let site = calendar::terminal(site);
        map::terminal(site)
    } else {
        site
    };
    site.assets(&ASSETS).stylesheet("waymark.css").htmx()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let url = std::env::var("DATABASE_URL")
        .map_err(|_| "set DATABASE_URL to a Postgres database (see the README)")?;
    let pool = db::connect(&url).await?;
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
    // Only `1`: `false`, `0` or empty, meant as off, mustn't turn it on.
    let link_keys = std::env::var("WAYMARK_LINK_KEYS").is_ok_and(|on| on == "1");
    site(pool, geocoder, sessions, link_keys).serve().await?;
    Ok(())
}

#[cfg(test)]
mod testing;

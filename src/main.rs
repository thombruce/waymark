//! Waymark: todos that know where and when, on Sherwood.
//!
//!   cargo run    # serve on :3000 (and SSH on :2222)
//!
//! `$DATABASE_URL` names the Postgres database (`docker compose up -d`
//! runs one; see the README), migrated on start. Places' addresses are located with
//! `$WAYMARK_GEOCODER_URL` (default OpenStreetMap's Nominatim), naming
//! `$WAYMARK_CONTACT` (an email or URL) in its User-Agent when set.

use axum::Extension;
use axum::routing::{get, post};
use include_dir::{Dir, include_dir};
use sherwood::{Action, Site};

use crate::db::Pool;

mod calendar;
mod checklist;
mod dates;
mod db;
mod map;
mod places;
mod schema;
mod tags;
mod todos;
mod views;

static CONTENT: Dir = include_dir!("$CARGO_MANIFEST_DIR/content");
// Served under /assets/: the stylesheet, the icon sprite, the drag-to-reorder
// script and SortableJS.
static ASSETS: Dir = include_dir!("$CARGO_MANIFEST_DIR/assets");

// ponytail: one list, no accounts. Anyone who can reach the server can edit
// it, so it's for running locally until accounts come.
// Without a geocoder, places aren't located (`places::locate` skips them).
fn site(pool: Pool, geocoder: Option<places::geocode::Geocoder>) -> Site<Pool> {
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
        .route(
            "/kinds/{id}/edit",
            get(places::kinds::edit).post(places::kinds::save),
        )
        .route("/kinds/{id}/delete", post(places::kinds::delete))
        .route("/todos/order", post(todos::order))
        .route(
            "/todos/{id}/edit",
            get(todos::edit::form).post(todos::edit::save),
        )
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
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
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
    let pool = db::connect(&url)
        .await
        .map_err(|err| -> Box<dyn std::error::Error> { err })?;
    site(pool, geocoder).serve().await?;
    Ok(())
}

#[cfg(test)]
mod testing;

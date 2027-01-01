// The map at /map: a day's todos by place, as a list and (with JS) a
// Leaflet map; over SSH, places with their todos.
use crate::db::Pool;

mod model;
mod store;
mod web;

pub mod ssh;

#[cfg(test)]
mod tests;

// The map's route and nav entry.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::get;
    use sherwood::accounts::signed_in;
    site.route("/map", signed_in(get(web::show)))
        .nav("/map", "Map")
}

// The map over SSH, places with their todos, for visitors signed in by a
// key.
pub fn terminal(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    site.screen("/map", ssh::text)
}

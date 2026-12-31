// The map at /map: a day's todos by place, as a list and (with JS) a
// Leaflet map; over SSH, places with their todos.
use crate::db::Pool;

mod model;
mod store;
mod web;

pub mod ssh;

#[cfg(test)]
mod tests;

// The map's route and nav entry, and its screen over SSH.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::get;
    use sherwood::accounts::signed_in;
    site.route("/map", signed_in(get(web::show)))
        .nav("/map", "Map", 6)
        .screen("/map", ssh::text)
}

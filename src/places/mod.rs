// Named places (and their kinds, `kinds`): the list at /places, each
// place's page and its checklist, editing, and locating an address
// (`geocode`).
use crate::db::Pool;

mod html;
mod model;
mod store;
mod web;

pub mod geocode;
pub mod kinds;

#[cfg(test)]
mod tests;

pub use model::*;
pub use store::*;

// Places' routes (and their kinds'), and the nav entry.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::{get, post};
    use sherwood::accounts::signed_in;
    site.route("/places", signed_in(get(web::show).post(web::add)))
        .route("/places/{id}", signed_in(get(web::here)))
        .route("/places/{id}/tick", signed_in(post(web::tick)))
        .route(
            "/places/{id}/edit",
            signed_in(get(web::edit).post(web::save)),
        )
        .route(
            "/places/{id}/locate",
            signed_in(get(web::locate).post(web::pick)),
        )
        .route("/places/{id}/delete", signed_in(post(web::delete)))
        .route(
            "/kinds/{id}/edit",
            signed_in(get(kinds::edit).post(kinds::save)),
        )
        .route("/kinds/{id}/delete", signed_in(post(kinds::delete)))
        .nav("/places", "Places", 5)
}

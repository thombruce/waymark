// Saved views at /views: a filter and how done todos show, each a
// checklist page.
use crate::db::Pool;

mod html;
mod model;
mod store;
mod web;

#[cfg(test)]
mod tests;

// Saved views' routes and nav entry.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::{get, post};
    use sherwood::accounts::signed_in;
    site.route("/views", signed_in(get(web::show).post(web::add)))
        .route("/views/{id}", signed_in(get(web::view)))
        .route("/views/{id}/tick", signed_in(post(web::tick)))
        .route(
            "/views/{id}/edit",
            signed_in(get(web::edit).post(web::save)),
        )
        .route("/views/{id}/delete", signed_in(post(web::delete)))
        .nav("/views", "Views", 7)
}

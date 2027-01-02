// Events at /events: places in time (a birthday, Christmas, a ski trip),
// a day or a span of days, repeating or not, optionally at a place. Their
// own model, not a kind of todo: things happen at them, they aren't done.
use crate::db::Pool;

mod html;
mod model;
mod store;
mod web;

#[cfg(test)]
mod tests;

pub use store::{DayEvent, choices, on_days};

// Events' routes and nav entry.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::{get, post};
    use sherwood::accounts::signed_in;
    site.route("/events", signed_in(get(web::show).post(web::add)))
        .route("/events/{id}", signed_in(get(web::here)))
        .route(
            "/events/{id}/edit",
            signed_in(get(web::edit).post(web::save)),
        )
        .route("/events/{id}/delete", signed_in(post(web::delete)))
        .nav("/events", "Events")
}

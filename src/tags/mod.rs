// Tags (`+ski-trip`): names and `+tags` in titles (`model`), the store,
// and each tag's page.
mod model;
mod store;
mod web;

#[cfg(test)]
mod tests;

pub use model::*;
pub use store::*;

// Each tag's page (reached from its `+tag` links; no nav entry).
pub fn mount(site: sherwood::Site<crate::db::Pool>) -> sherwood::Site<crate::db::Pool> {
    use axum::routing::{get, post};
    use sherwood::accounts::signed_in;
    site.route(
        "/tags/{name}",
        signed_in(get(web::show).post(web::add_todo)),
    )
    .route("/tags/{name}/tick", signed_in(post(web::tick)))
}

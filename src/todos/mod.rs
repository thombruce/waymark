// The todo list and everything a todo is: its model (title, due date,
// place or kind, rule, tags, sub-tasks), the store (all its SQL), the
// list's routes and markup, its edit page, and the list over SSH.
use crate::db::Pool;

mod html;
mod model;
mod store;
mod web;

pub mod edit;
pub mod repeat;
pub mod ssh;

#[cfg(test)]
mod tests;

pub use html::*;
pub use model::*;
pub use store::*;
pub use web::UNAVAILABLE;

// The list's routes (the list, its edit pages, sub-tasks, ticking,
// moving, ordering) and its nav entry.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::{get, post};
    use sherwood::accounts::signed_in;
    site.route("/todos", signed_in(get(web::show).post(web::add)))
        .route("/todos/order", signed_in(post(web::order)))
        .route(
            "/todos/{id}/edit",
            signed_in(get(edit::form).post(edit::save)),
        )
        .route("/todos/{id}/subtasks", signed_in(post(web::add_subtask)))
        .route("/todos/{id}/done", signed_in(post(web::done)))
        .route("/todos/{id}/delete", signed_in(post(web::delete)))
        .route("/todos/{id}/up", signed_in(post(web::move_up)))
        .route("/todos/{id}/down", signed_in(post(web::move_down)))
        .nav("/todos", "Todos")
}

// The list over SSH, a key a write: for visitors signed in by a linked key
// (`WAYMARK_LINK_KEYS`), as every key is signed-in only.
pub fn terminal(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use sherwood::Action;
    site.screen("/todos", ssh::text)
        .action(
            "/todos",
            Action::new('a', "add", "New todo").signed_in(),
            ssh::add,
        )
        .action(
            "/todos",
            Action::new('s', "sub-task", "Number and title").signed_in(),
            ssh::subtask,
        )
        .action(
            "/todos",
            Action::new('d', "done/undo", "Number").signed_in(),
            ssh::done,
        )
        .action(
            "/todos",
            Action::new('w', "when", "Number and date").signed_in(),
            ssh::due,
        )
        .action(
            "/todos",
            Action::new('x', "delete", "Number").signed_in(),
            ssh::delete,
        )
        .action(
            "/todos",
            Action::new('k', "up", "Number").signed_in(),
            |ctx, input| ssh::move_by(ctx, input, Direction::Up),
        )
        .action(
            "/todos",
            Action::new('j', "down", "Number").signed_in(),
            |ctx, input| ssh::move_by(ctx, input, Direction::Down),
        )
}

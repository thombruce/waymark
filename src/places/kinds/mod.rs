// Kinds of place ("supermarket", "chemist"): a place can be several (set on
// its edit page, where a new one can be named), and a todo can be at a kind,
// meaning any place of it, instead of one place. The places page lists them
// with their places; each has an edit page to rename or delete it.
mod html;
mod model;
mod store;
mod web;

pub use html::*;
pub use model::*;
pub use store::*;
pub use web::*;

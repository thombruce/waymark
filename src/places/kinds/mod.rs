// Kinds of place ("supermarket", "chemist"): a place can be several (set on
// its edit page, where a new one can be named), and a todo can be at kinds,
// meaning any place of each, as well as places. The places page lists them
// with their places; each has an edit page to rename or delete it.
mod html;
mod model;
mod store;
mod web;

pub use html::*;
pub use model::*;
pub use store::*;
pub use web::*;

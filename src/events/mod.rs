// Events at /events: places in time (a birthday, Christmas, a ski trip),
// a day or a span of days, repeating or not, optionally at a place. Their
// own model, not a kind of todo: things happen at them, they aren't done.
mod html;
mod model;
mod store;
mod web;

#[cfg(test)]
mod tests;

pub use store::{choices, on_days};
pub use web::*;

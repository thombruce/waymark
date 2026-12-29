// The map at /map: a day's todos by place, as a list and (with JS) a
// Leaflet map; over SSH, places with their todos.
mod model;
mod store;
mod web;

pub mod ssh;

#[cfg(test)]
mod tests;

pub use web::*;

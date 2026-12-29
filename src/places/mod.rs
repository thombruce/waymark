// Named places (and their kinds, `kinds`): the list at /places, each
// place's page and its checklist, editing, and locating an address
// (`geocode`).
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
pub use web::*;

// Accounts: who's signed in, and the commands that make accounts (sign-up
// is closed). Started from the guestbook's; Waymark owns this code.
mod auth;
mod html;
mod model;
mod sessions;
mod store;
mod web;

pub mod cli;

#[cfg(test)]
mod tests;

pub use auth::layer;
pub use sessions::Sessions;
#[cfg(test)]
pub use store::insert;
pub use store::session_store;
pub use web::*;

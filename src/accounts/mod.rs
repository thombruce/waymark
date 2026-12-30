// Accounts: who's signed in, and the commands that make accounts (sign-up
// is closed). Started from the guestbook's; Waymark owns this code.
mod auth;
mod html;
pub mod keys;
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
pub use store::{session_store, ssh_identity, ssh_owner};

// What an SSH screen says to a visitor it doesn't know.
pub const SSH_SIGN_IN: &str =
    "Sign in to see your list: on the web, signed in, link your SSH key under SSH keys.";
pub use web::*;

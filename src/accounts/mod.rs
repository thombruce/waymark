// Accounts are Sherwood's (`sherwood::accounts`): Waymark keeps its `users`
// and `ssh_keys` tables and writes their queries (`Db`), and Sherwood signs
// people in, on the web and over SSH. Sign-up is closed: accounts are made
// by command (`sherwood::accounts::cli`, from `main`). `Owner` is the
// signed-in account as every store function takes it.
mod model;
mod store;
mod web;

#[cfg(test)]
mod tests;

pub use store::{Db, currency, session_store, ssh_owner};
pub use web::Owner;

// What an SSH screen says to a visitor it doesn't know.
pub const SSH_SIGN_IN: &str =
    "Sign in to see your list: link this key with a code from SSH keys, on the web.";

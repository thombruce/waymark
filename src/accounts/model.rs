// An account, the login form as posted, and the rules a name and a password
// keep.
use std::fmt;
use std::ops::RangeInclusive;

use axum_login::AuthUser;
use serde::Deserialize;

const USERNAME: RangeInclusive<usize> = 3..=30;
const PASSWORD: RangeInclusive<usize> = 8..=1024;

#[derive(Clone)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub(super) password_hash: String,
}

// Without the hash, which mustn't reach a log.
impl fmt::Debug for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("User")
            .field("id", &self.id)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

impl AuthUser for User {
    type Id = i64;

    fn id(&self) -> i64 {
        self.id
    }

    // Changing the password changes this, which signs out every session.
    fn session_auth_hash(&self) -> &[u8] {
        self.password_hash.as_bytes()
    }
}

// The login form. `next`: where to go after, a path on this site.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Credentials {
    pub(super) username: String,
    pub(super) password: String,
    pub(super) next: String,
}

// A name for a new account, or why not.
pub(super) fn check_username(name: &str) -> Result<(), &'static str> {
    if !USERNAME.contains(&name.chars().count()) {
        Err("Use 3 to 30 characters for the name.")
    } else if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        Err("Use letters, digits, - or _ in the name.")
    } else {
        Ok(())
    }
}

pub(super) fn check_password(password: &str) -> Result<(), &'static str> {
    if PASSWORD.contains(&password.chars().count()) {
        Ok(())
    } else {
        Err("Use 8 to 1024 characters for the password.")
    }
}

// Where to go after logging in: `next` if it's a path on this site, else
// the list. Not `//host` or `/\host`, which browsers take as another site.
pub(super) fn after_login(next: &str) -> &str {
    let local = next.starts_with('/') && !next.starts_with("//") && !next.starts_with("/\\");
    if local { next } else { "/todos" }
}

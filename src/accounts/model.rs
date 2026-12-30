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
    // What a session holds to notice a password change: a digest of the
    // hash, not the hash, which session rows (and their backups) would
    // otherwise carry, crackable offline.
    auth_hash: [u8; 32],
}

impl User {
    pub(super) fn new(id: i64, username: String, password_hash: String) -> Self {
        use sha2::{Digest, Sha256};
        let auth_hash = Sha256::digest(password_hash.as_bytes()).into();
        Self {
            id,
            username,
            password_hash,
            auth_hash,
        }
    }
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
        &self.auth_hash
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
    if !PASSWORD.contains(&password.chars().count()) {
        Err("Use 8 to 1024 characters for the password.")
    } else if password.chars().any(char::is_control) {
        // Not typeable in a browser's password field.
        Err("Leave control characters (tabs, newlines) out of the password.")
    } else {
        Ok(())
    }
}

// Where to go after logging in: `next` if it's a path on this site, else
// the list. Visible ASCII only, and no backslash: browsers drop tabs and
// newlines from a URL and read `\` as `/`, so `/<tab>/host` and `/\host`
// would both be `//host`, another site.
pub(super) fn after_login(next: &str) -> &str {
    let local = next.starts_with('/')
        && !next.starts_with("//")
        && next.bytes().all(|b| b.is_ascii_graphic() && b != b'\\');
    if local { next } else { "/todos" }
}

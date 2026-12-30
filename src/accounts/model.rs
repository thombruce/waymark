// An account, as Sherwood signs it in.
use std::fmt;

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

impl sherwood::accounts::Account for User {
    fn id(&self) -> i64 {
        self.id
    }

    fn name(&self) -> &str {
        &self.username
    }

    fn password_hash(&self) -> &str {
        &self.password_hash
    }
}

// axum-login's backend: checking a name and password, and finding a
// session's account.
use std::sync::LazyLock;

use axum_login::AuthnBackend;

use super::model::{Credentials, User};
use super::store;
use crate::db::{self, Pool};

pub type AuthSession = axum_login::AuthSession<Backend>;

#[derive(Clone)]
pub struct Backend {
    pool: Pool,
}

impl Backend {
    pub const fn new(pool: Pool) -> Self {
        Self { pool }
    }
}

// What an unknown name's password is checked against, so a login takes as
// long whether or not the name exists (argon2's time would otherwise tell).
static NOBODY: LazyLock<String> = LazyLock::new(|| password_auth::generate_hash("nobody"));

impl AuthnBackend for Backend {
    type User = User;
    type Credentials = Credentials;
    type Error = Error;

    async fn authenticate(&self, creds: Credentials) -> Result<Option<User>, Error> {
        let user = store::by_name(&self.pool, creds.username.trim()).await?;
        let hash = user
            .as_ref()
            .map_or_else(|| NOBODY.clone(), |user| user.password_hash.clone());
        // Argon2 is slow by design: off the async workers.
        let valid = tokio::task::spawn_blocking(move || {
            password_auth::verify_password(creds.password, &hash).is_ok()
        })
        .await?;
        Ok(user.filter(|_| valid))
    }

    async fn get_user(&self, id: &i64) -> Result<Option<User>, Error> {
        Ok(store::by_id(&self.pool, *id).await?)
    }
}

#[derive(Debug)]
pub enum Error {
    Db(db::Error),
    Task(tokio::task::JoinError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Db(err) => err.fmt(f),
            Self::Task(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<db::Error> for Error {
    fn from(err: db::Error) -> Self {
        Self::Db(err)
    }
}

impl From<tokio::task::JoinError> for Error {
    fn from(err: tokio::task::JoinError) -> Self {
        Self::Task(err)
    }
}

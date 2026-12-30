// axum-login's backend: checking a name and password, and finding a
// session's account.
use std::sync::LazyLock;
use std::time::Duration;

use super::sessions::Sessions;
use axum_login::{AuthManagerLayer, AuthManagerLayerBuilder, AuthnBackend};
use tokio::sync::Semaphore;
use tower_sessions::cookie::SameSite;
use tower_sessions::cookie::time::Duration as CookieDuration;
use tower_sessions::{Expiry, SessionManagerLayer};

use super::model::{Credentials, User};
use super::store;
use crate::db::{self, Pool};

pub type AuthSession = axum_login::AuthSession<Backend>;

// Sessions, as cookies backed by `sessions` (the database), kept for 30
// days of inactivity: saved on every request, so each one moves the expiry
// on (a write per request); and who's signed in, by `Backend`.
pub fn layer(pool: Pool, sessions: Sessions) -> AuthManagerLayer<Backend, Sessions> {
    // Lax, not the default Strict: a link here from elsewhere arrives signed
    // in. Cross-site posts stay refused, by the browser (Lax cookies aren't
    // sent on them) and by Sherwood. Secure: HTTPS only, which browsers
    // count localhost as.
    // `__Host-`: the browser takes it only Secure, from this host, for /,
    // so a sibling subdomain can't plant one.
    let sessions = SessionManagerLayer::new(sessions)
        .with_name("__Host-id")
        .with_same_site(SameSite::Lax)
        .with_secure(true)
        .with_always_save(true)
        .with_expiry(Expiry::OnInactivity(CookieDuration::days(30)));
    AuthManagerLayerBuilder::new(Backend::new(pool), sessions).build()
}

#[derive(Clone)]
pub struct Backend {
    pool: Pool,
}

impl Backend {
    // `NOBODY` made now, not on the first unknown name's login, which would
    // take longer (and on an async worker).
    pub fn new(pool: Pool) -> Self {
        LazyLock::force(&NOBODY);
        Self { pool }
    }
}

// Argon2 checks at once: each takes ~19 MiB, so a burst of logins can't
// take the machine's memory (the per-client rate limit doesn't see a burst
// spread over clients, or any client behind a proxy it can't see past).
static CHECKS: Semaphore = Semaphore::const_new(4);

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
        // Argon2 is slow by design: off the async workers, a few at a time.
        // The permit goes with the check, which runs to the end even if the
        // request is dropped (a client gone), so the cap holds then too; a
        // wait over 5s is refused (busy) rather than queued for ever.
        let permit = tokio::time::timeout(Duration::from_secs(5), CHECKS.acquire())
            .await
            .map_err(|_| Error::Busy)?
            .map_err(|_| Error::Busy)?;
        let valid = tokio::task::spawn_blocking(move || {
            let _permit = permit;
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
    // Too many logins being checked at once.
    Busy,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Db(err) => err.fmt(f),
            Self::Task(err) => err.fmt(f),
            Self::Busy => f.write_str("too many logins at once"),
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

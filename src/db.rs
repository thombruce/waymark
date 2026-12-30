// The database: Postgres through sqlx (a pool, the site's state), its
// migrations (embedded, run on start), and what a failed write says.
use std::time::Duration;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

pub type Pool = PgPool;
pub type Error = sqlx::Error;

// A pool for `url`, its database brought up to date first.
pub async fn connect(url: &str) -> Result<Pool, Error> {
    connect_with(url.parse()?).await
}

// Likewise from options (the tests' own database and schema). A request
// waits at most a few seconds for a connection, then fails rather than
// hangs.
pub async fn connect_with(options: PgConnectOptions) -> Result<Pool, Error> {
    let pool = PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

// What a failed write says: a name already taken (the names' unique
// indexes), or a row it names gone (deleted since).
pub trait Refused {
    fn is_unique_violation(&self) -> bool;
    fn is_foreign_key_violation(&self) -> bool;
}

impl Refused for Error {
    fn is_unique_violation(&self) -> bool {
        self.as_database_error()
            .is_some_and(sqlx::error::DatabaseError::is_unique_violation)
    }

    fn is_foreign_key_violation(&self) -> bool {
        self.as_database_error()
            .is_some_and(sqlx::error::DatabaseError::is_foreign_key_violation)
    }
}

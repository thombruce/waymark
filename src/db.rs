// The database: Postgres through sqlx (a pool, the site's state), its
// migrations (embedded, run on start), the writes' lock, and what a
// failed write says.
use std::time::Duration;

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgConnection, PgPool};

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

// Writes go one at a time, as they did on SQLite (`BEGIN IMMEDIATE`):
// every write is a transaction that takes this lock first, held until it
// ends. So positions don't tie, moves, tags and cascading deletes can't
// deadlock, and each statement after it sees every earlier write (a
// repeating todo's next copy, a parent deleted meanwhile). It waits at most
// a few seconds, then the write fails rather than holding its connection.
// ponytail: one lock for everything (the whole database, tests' schemas
// too); a key per account once there are accounts, so one account's writes
// don't wait on another's. Its ceilings, unreachable for one user: writes
// queued on it hold their connections, so ten at once leave reads waiting
// (up to the 5s); and a timed-out one answers "can't reach its database"
// (a 500), where "busy, try again" would be truer (SQLSTATE 55P03).
pub async fn write_lock(conn: &mut PgConnection) -> Result<(), Error> {
    const KEY: i64 = 0x0077_6179_6d61_726b; // "waymark"
    sqlx::query!("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *conn)
        .await?;
    sqlx::query!("SELECT pg_advisory_xact_lock($1)", KEY)
        .execute(conn)
        .await?;
    Ok(())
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

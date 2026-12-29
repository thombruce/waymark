// The database: Postgres through Diesel (async, a deadpool pool), its
// migrations (embedded, run on start), and the one error stores return.
use std::fmt;
use std::time::Duration;

use diesel::result::{DatabaseErrorKind, Error as QueryError};
use diesel_async::AsyncPgConnection;
use diesel_async::async_connection_wrapper::AsyncConnectionWrapper;
use diesel_async::pooled_connection::AsyncDieselConnectionManager;
use diesel_async::pooled_connection::deadpool::{self, PoolError};
use diesel_async::{AsyncConnection, RunQueryDsl};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

pub type Pool = deadpool::Pool<AsyncPgConnection>;
pub type Conn = AsyncPgConnection;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

// A pool for `url`, its database brought up to date first. A request
// waits at most a few seconds for a connection (deadpool's default is
// forever), so a busy pool answers with an error rather than hanging.
pub async fn connect(url: &str) -> Result<Pool, Box<dyn std::error::Error + Send + Sync>> {
    migrate(url).await?;
    let manager = AsyncDieselConnectionManager::<AsyncPgConnection>::new(url);
    let timeout = Some(Duration::from_secs(5));
    Ok(Pool::builder(manager)
        .wait_timeout(timeout)
        .create_timeout(timeout)
        .runtime(::deadpool::Runtime::Tokio1)
        .build()?)
}

// Writes go one at a time, as they did on SQLite (`BEGIN IMMEDIATE`):
// each transaction that reads and then writes takes this lock first, held
// until it ends. So positions don't tie, moves and tags can't deadlock, and
// each statement after it sees every earlier write (a repeating todo's
// next copy, say). Single-statement writes don't need it.
// ponytail: one lock for everything; a key per account once there are
// accounts, so one account's writes don't wait on another's.
pub async fn write_lock<C: AsyncConnection<Backend = diesel::pg::Pg>>(
    conn: &mut C,
) -> diesel::QueryResult<()> {
    const KEY: i64 = 0x0077_6179_6d61_726b; // "waymark"
    diesel::sql_query("SELECT pg_advisory_xact_lock($1)")
        .bind::<diesel::sql_types::BigInt, _>(KEY)
        .execute(conn)
        .await?;
    Ok(())
}

// Diesel's migrations are synchronous: run on a blocking thread, over a
// connection that wraps the async one.
pub async fn migrate(url: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut conn =
            <AsyncConnectionWrapper<AsyncPgConnection> as diesel::Connection>::establish(&url)?;
        conn.run_pending_migrations(MIGRATIONS)?;
        Ok(())
    })
    .await?
}

// No connection to be had, or a query failed.
#[derive(Debug)]
pub enum Error {
    Pool(PoolError),
    Query(QueryError),
}

impl Error {
    // A write refused for a name already taken (the names' unique indexes).
    pub const fn is_unique_violation(&self) -> bool {
        matches!(
            self,
            Self::Query(QueryError::DatabaseError(
                DatabaseErrorKind::UniqueViolation,
                _
            ))
        )
    }

    // A write refused because a row it names is gone (deleted since).
    pub const fn is_foreign_key_violation(&self) -> bool {
        matches!(
            self,
            Self::Query(QueryError::DatabaseError(
                DatabaseErrorKind::ForeignKeyViolation,
                _
            ))
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pool(err) => write!(f, "no database connection: {err}"),
            Self::Query(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Pool(err) => Some(err),
            Self::Query(err) => Some(err),
        }
    }
}

impl From<PoolError> for Error {
    fn from(err: PoolError) -> Self {
        Self::Pool(err)
    }
}

impl From<QueryError> for Error {
    fn from(err: QueryError) -> Self {
        Self::Query(err)
    }
}

// The database: Postgres through sqlx (a pool, the site's state), the
// writes' lock, and what a failed write says. Its migrations are
// Sherwood's to run (`Site::migrations`, in `main`).
use std::time::Duration;

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgConnection, PgPool};

use crate::accounts::Owner;

pub type Pool = PgPool;
pub type Error = sqlx::Error;

// A pool for `url`.
pub async fn connect(url: &str) -> Result<Pool, Error> {
    connect_with(url.parse()?).await
}

// Likewise from options (the tests' own database and schema). A request
// waits at most 30s for a connection (sqlx's default, kept explicit),
// then fails rather than hangs: long enough for a paused database to wake
// (Fly's Developer plan pauses one with no client, and wakes it in
// 15-25s), so a deploy's `migrate`, a machine starting, or the first
// request after a quiet spell waits for it.
// JIT off: the planner's estimate of `todo_rows`' recursive walk depends
// on the data's shape and can be off by orders of magnitude (wide trees
// with a second level worst), tripping JIT where compiling costs far more
// than the query (785ms against 45ms at 5,000 todos, measured); it never
// made one faster. A connection option, so it needs a direct connection,
// not a transaction pooler.
pub async fn connect_with(options: PgConnectOptions) -> Result<Pool, Error> {
    PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(30))
        .connect_with(options.options([("jit", "off")]))
        .await
}

// An account's writes go one at a time, as they did on SQLite (`BEGIN
// IMMEDIATE`): every write to its data is a transaction that takes this
// lock first, held until it ends. So positions don't tie, moves and
// cascading deletes can't deadlock, and each statement after it sees every
// earlier write (a repeating todo's next copy, a parent deleted meanwhile).
// One lock per account, as writes never cross accounts (the foreign keys),
// so one's don't wait on another's. It waits at most a few seconds, then
// the write fails rather than holding its connection.
// The key is a pair, Waymark's class and the account's id: pairs are a key
// space of their own, apart from single keys (sqlx's migration lock's).
// ponytail: an id past 2^31 is refused (int4); hash it into the pair then
// (two accounts on one key would only share a lock, never miss one).
// Deleting an account (nothing does yet) must take its lock first: its
// cascade against the account's own writes could otherwise deadlock.
// Its ceilings, unreachable for one person: one account's writes queued on
// it hold their connections, so ten at once leave reads waiting (up to the
// 5s); and a timed-out one answers "can't reach its database" (a 500),
// where "busy, try again" would be truer (SQLSTATE 55P03).
pub async fn write_lock(conn: &mut PgConnection, owner: Owner) -> Result<(), Error> {
    const CLASS: i32 = 0x776d; // "wm"
    sqlx::query!("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "SELECT pg_advisory_xact_lock($1::int4, ($2::int8)::int4)",
        CLASS,
        owner.id()
    )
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

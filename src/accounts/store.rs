// Accounts in the database, and the sessions' store.
use tower_sessions_sqlx_store::PostgresStore;

use super::sessions::Sessions;

use super::model::User;
use super::web::Owner;
use sherwood::SshKey;

use crate::db::{Error, Pool};

// By name, ignoring case (citext).
pub(super) async fn by_name(pool: &Pool, name: &str) -> Result<Option<User>, Error> {
    let row = sqlx::query!(
        r#"SELECT id, username::text AS "username!", password_hash FROM users
           WHERE username = $1::text::citext"#,
        name
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| User::new(row.id, row.username, row.password_hash)))
}

pub(super) async fn by_id(pool: &Pool, id: i64) -> Result<Option<User>, Error> {
    let row = sqlx::query!(
        r#"SELECT id, username::text AS "username!", password_hash FROM users WHERE id = $1"#,
        id
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| User::new(row.id, row.username, row.password_hash)))
}

// A new account; its id. A name taken (ignoring case) is a unique violation.
pub async fn insert(pool: &Pool, name: &str, password_hash: &str) -> Result<i64, Error> {
    let id = sqlx::query_scalar!(
        "INSERT INTO users (username, password_hash) VALUES ($1::text, $2) RETURNING id",
        name,
        password_hash
    )
    .fetch_one(pool)
    .await?;
    Ok(id)
}

// False if there's no such account.
pub(super) async fn set_password(
    pool: &Pool,
    name: &str,
    password_hash: &str,
) -> Result<bool, Error> {
    let saved = sqlx::query!(
        "UPDATE users SET password_hash = $1 WHERE username = $2::text::citext",
        password_hash,
        name
    )
    .execute(pool)
    .await?;
    Ok(saved.rows_affected() > 0)
}

// Sessions in the `sessions` table of the connection's schema (`public`,
// or a test's own), rather than the store's default `tower_sessions`
// schema, which every test would share.
pub async fn session_store(
    pool: &Pool,
) -> Result<Sessions, Box<dyn std::error::Error + Send + Sync>> {
    let schema: String = sqlx::query_scalar!(r#"SELECT current_schema() AS "schema!""#)
        .fetch_one(pool)
        .await?;
    let store = PostgresStore::new(pool.clone())
        .with_schema_name(schema)?
        .with_table_name("sessions")?;
    Ok(Sessions::new(store, pool.clone()))
}

// An SSH visitor's account, by the name Sherwood's key lookup gave
// (`ScreenContext::user`); None for an anonymous one.
pub async fn ssh_owner(pool: &Pool, user: Option<String>) -> Result<Option<Owner>, Error> {
    let Some(name) = user else {
        return Ok(None);
    };
    Ok(by_name(pool, &name).await?.map(|user| Owner(user.id)))
}

// Sherwood's SSH key lookup (`Site::ssh_identity`), after the visitor has
// proved they hold the key: the name of the account it's linked to, which
// `ssh_owner` then finds again (per screen; fine while names never change).
// An open SSH session keeps its account after its key is removed, until
// it disconnects.
pub async fn ssh_identity(pool: Pool, key: SshKey) -> Result<Option<String>, Error> {
    sqlx::query_scalar!(
        "SELECT u.username::text AS \"name!\" FROM ssh_keys k JOIN users u ON u.id = k.user_id
         WHERE k.fingerprint = $1",
        key.fingerprint()
    )
    .fetch_optional(&pool)
    .await
}

// One of an account's linked keys, as its keys page lists it.
pub(super) struct Linked {
    pub id: i64,
    pub fingerprint: String,
    pub added: time::Date,
}

pub(super) async fn keys(pool: &Pool, owner: Owner) -> Result<Vec<Linked>, Error> {
    sqlx::query_as!(
        Linked,
        "SELECT id, fingerprint, added FROM ssh_keys WHERE user_id = $1 ORDER BY id",
        owner.0
    )
    .fetch_all(pool)
    .await
}

// A key linked to any account already is a unique violation. (One
// statement on its own table, so no write lock.)
pub(super) async fn link(pool: &Pool, owner: Owner, key: &SshKey) -> Result<(), Error> {
    sqlx::query!(
        "INSERT INTO ssh_keys (user_id, key, fingerprint) VALUES ($1, $2, $3)",
        owner.0,
        key.openssh(),
        key.fingerprint()
    )
    .execute(pool)
    .await?;
    Ok(())
}

// False if the account has no such key.
pub(super) async fn unlink(pool: &Pool, owner: Owner, id: i64) -> Result<bool, Error> {
    let gone = sqlx::query!(
        "DELETE FROM ssh_keys WHERE id = $1 AND user_id = $2",
        id,
        owner.0
    )
    .execute(pool)
    .await?;
    Ok(gone.rows_affected() > 0)
}

// Accounts in the database, and the sessions' store.
use tower_sessions_sqlx_store::PostgresStore;

use super::sessions::Sessions;

use super::model::User;
use super::web::Owner;
use crate::db::{self, Error, Pool};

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
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO users (username, password_hash) VALUES ($1::text, $2) RETURNING id",
        name,
        password_hash
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

// False if there's no such account.
pub(super) async fn set_password(
    pool: &Pool,
    name: &str,
    password_hash: &str,
) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let saved = sqlx::query!(
        "UPDATE users SET password_hash = $1 WHERE username = $2::text::citext",
        password_hash,
        name
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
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

// Sherwood's SSH key lookup (`Site::ssh_identity`): the account a key is
// linked to.
// ponytail: no keys yet, so no one; linking keys to accounts is next.
#[allow(clippy::unused_async)]
pub async fn ssh_identity(_pool: Pool, _key: sherwood::SshKey) -> Result<Option<String>, Error> {
    Ok(None)
}

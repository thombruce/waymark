// Accounts and their SSH keys in the database, as Sherwood's accounts take
// them (`Store`, `KeyStore`), and the sessions' store.
use sherwood::accounts::{Inserted, Key, KeyStore, Store};
use sherwood::{ScreenContext, SshKey};
use tower_sessions_sqlx_store::PostgresStore;

use super::model::User;
use super::web::Owner;
use crate::db::{Error, Pool, Refused};

// The database, as Sherwood's accounts see it: a newtype, as the orphan
// rule keeps Sherwood's traits off sqlx's pool. Names ignore case (citext);
// account writes are single statements on their own tables, so they take
// no write lock.
#[derive(Clone)]
pub struct Db(pub Pool);

impl Store for Db {
    type Account = User;
    type Error = Error;

    async fn by_id(&self, id: i64) -> Result<Option<User>, Error> {
        sqlx::query_as!(
            User,
            r#"SELECT id, username::text AS "username!", password_hash FROM users WHERE id = $1"#,
            id
        )
        .fetch_optional(&self.0)
        .await
    }

    async fn by_name(&self, name: &str) -> Result<Option<User>, Error> {
        sqlx::query_as!(
            User,
            r#"SELECT id, username::text AS "username!", password_hash FROM users
               WHERE username = $1::text::citext"#,
            name
        )
        .fetch_optional(&self.0)
        .await
    }

    async fn insert(&self, name: &str, hash: &str) -> Result<Inserted<User>, Error> {
        let inserted = sqlx::query_as!(
            User,
            r#"INSERT INTO users (username, password_hash) VALUES ($1::text, $2)
               RETURNING id, username::text AS "username!", password_hash"#,
            name,
            hash
        )
        .fetch_one(&self.0)
        .await;
        match inserted {
            Ok(user) => Ok(Inserted::Made(user)),
            Err(err) if err.is_unique_violation() => Ok(Inserted::Taken),
            Err(err) => Err(err),
        }
    }

    async fn set_password_hash(&self, name: &str, hash: &str) -> Result<bool, Error> {
        let saved = sqlx::query!(
            "UPDATE users SET password_hash = $1 WHERE username = $2::text::citext",
            hash,
            name
        )
        .execute(&self.0)
        .await?;
        Ok(saved.rows_affected() > 0)
    }
}

impl KeyStore for Db {
    async fn by_fingerprint(&self, fingerprint: &str) -> Result<Option<User>, Error> {
        sqlx::query_as!(
            User,
            r#"SELECT u.id, u.username::text AS "username!", u.password_hash
               FROM ssh_keys k JOIN users u ON u.id = k.user_id WHERE k.fingerprint = $1"#,
            fingerprint
        )
        .fetch_optional(&self.0)
        .await
    }

    async fn link_key(&self, account: i64, key: &SshKey) -> Result<Inserted<Key>, Error> {
        // Dated by Waymark's day (UTC, `dates::today`), not the database
        // server's timezone, which can be a day apart near midnight.
        let inserted = sqlx::query!(
            "INSERT INTO ssh_keys (user_id, key, fingerprint, added) VALUES ($1, $2, $3, $4)
             RETURNING id, added",
            account,
            key.openssh(),
            key.fingerprint(),
            crate::dates::today()
        )
        .fetch_one(&self.0)
        .await;
        match inserted {
            Ok(row) => Ok(Inserted::Made(listed(row.id, key.fingerprint(), row.added))),
            Err(err) if err.is_unique_violation() => Ok(Inserted::Taken),
            Err(err) => Err(err),
        }
    }

    async fn keys(&self, account: i64) -> Result<Vec<Key>, Error> {
        let rows = sqlx::query!(
            "SELECT id, fingerprint, added FROM ssh_keys WHERE user_id = $1 ORDER BY id",
            account
        )
        .fetch_all(&self.0)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| listed(row.id, &row.fingerprint, row.added))
            .collect())
    }

    async fn unlink_key(&self, account: i64, key: i64) -> Result<bool, Error> {
        let gone = sqlx::query!(
            "DELETE FROM ssh_keys WHERE id = $1 AND user_id = $2",
            key,
            account
        )
        .execute(&self.0)
        .await?;
        Ok(gone.rows_affected() > 0)
    }
}

// A key as the keys page lists it, dated ("30 Dec").
fn listed(id: i64, fingerprint: &str, added: time::Date) -> Key {
    Key::new(id, fingerprint).added(crate::dates::label(added, crate::dates::today()))
}

// Sessions in the `sessions` table of the connection's schema (`public`,
// or a test's own), rather than the store's default `tower_sessions`
// schema, which every test would share.
pub async fn session_store(
    pool: &Pool,
) -> Result<PostgresStore, Box<dyn std::error::Error + Send + Sync>> {
    let schema: String = sqlx::query_scalar!(r#"SELECT current_schema() AS "schema!""#)
        .fetch_one(pool)
        .await?;
    Ok(PostgresStore::new(pool.clone())
        .with_schema_name(schema)?
        .with_table_name("sessions")?)
}

// An SSH visitor's account, as the store functions take it: the account
// their key is linked to (`Site::ssh_keys`), None if they're anonymous.
pub fn ssh_owner<S>(ctx: &ScreenContext<S>) -> Option<Owner> {
    ctx.account::<User>().map(|user| Owner(user.id))
}

// The account's currency, a code ('GBP'): what every amount in it is in
// (`money`). For a form with no row of its own to carry it (a new event).
pub async fn currency(pool: &Pool, owner: Owner) -> Result<String, Error> {
    sqlx::query_scalar!("SELECT currency FROM users WHERE id = $1", owner.id())
        .fetch_one(pool)
        .await
}

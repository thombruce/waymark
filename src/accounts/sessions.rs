// The sessions' store: tower-sessions' Postgres store, except that saving
// only updates a session that's there. The store's own save is an upsert,
// and sessions are saved on every request (to keep 30 days of inactivity),
// so a request still running when the session was deleted (a logout, a new
// id at login) would write it back, signed in: a stolen cookie would
// outlive Log out. Updating, a deleted session stays deleted.
use async_trait::async_trait;
use tower_sessions::ExpiredDeletion;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{self, SessionStore};
use tower_sessions_sqlx_store::PostgresStore;

use crate::db::Pool;

#[derive(Clone, Debug)]
pub struct Sessions {
    store: PostgresStore,
    pool: Pool,
}

impl Sessions {
    pub(super) const fn new(store: PostgresStore, pool: Pool) -> Self {
        Self { store, pool }
    }
}

#[async_trait]
impl SessionStore for Sessions {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        self.store.create(record).await
    }

    // Encoded as the store encodes it (MessagePack), as it reads it back.
    async fn save(&self, record: &Record) -> session_store::Result<()> {
        let data = rmp_serde::to_vec(record)
            .map_err(|err| session_store::Error::Encode(err.to_string()))?;
        // Unqualified, through the search path: the same table the store
        // names by `current_schema()` (read at startup), as long as the
        // path isn't changed after.
        sqlx::query!(
            "UPDATE sessions SET data = $2, expiry_date = $3 WHERE id = $1",
            record.id.to_string(),
            data,
            record.expiry_date
        )
        .execute(&self.pool)
        .await
        .map_err(|err| session_store::Error::Backend(err.to_string()))?;
        Ok(())
    }

    async fn load(&self, id: &Id) -> session_store::Result<Option<Record>> {
        self.store.load(id).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.store.delete(id).await
    }
}

#[async_trait]
impl ExpiredDeletion for Sessions {
    async fn delete_expired(&self) -> session_store::Result<()> {
        self.store.delete_expired().await
    }
}

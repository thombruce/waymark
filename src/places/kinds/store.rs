// Kinds in the database, and places' links to them, each account's its own.
use sqlx::PgConnection;

use super::model::Kind;
use crate::accounts::Owner;
use crate::db::{self, Error, Pool};

// Every kind, by name (citext: ignoring case).
pub async fn all(pool: &Pool, owner: Owner) -> Result<Vec<Kind>, Error> {
    sqlx::query_as!(
        Kind,
        r#"SELECT id, name::text AS "name!" FROM kinds WHERE user_id = $1 ORDER BY name, id"#,
        owner.id()
    )
    .fetch_all(pool)
    .await
}

// The names of the kinds a place is.
pub async fn names_of(pool: &Pool, owner: Owner, place: i64) -> Result<Vec<String>, Error> {
    sqlx::query_scalar!(
        r#"SELECT k.name::text AS "name!" FROM kinds k JOIN place_kinds pk ON pk.kind_id = k.id
           WHERE pk.place_id = $1 AND pk.user_id = $2 ORDER BY k.name"#,
        place,
        owner.id()
    )
    .fetch_all(pool)
    .await
}

// The kinds a place is.
pub async fn of_place(pool: &Pool, owner: Owner, place: i64) -> Result<Vec<i64>, Error> {
    sqlx::query_scalar!(
        "SELECT kind_id FROM place_kinds WHERE place_id = $1 AND user_id = $2",
        place,
        owner.id()
    )
    .fetch_all(pool)
    .await
}

// Each kind with the names of the places that are it (none, for a kind no
// place is yet).
pub async fn with_places(pool: &Pool, owner: Owner) -> Result<Vec<(Kind, Vec<String>)>, Error> {
    let kinds = all(pool, owner).await?;
    let links = sqlx::query!(
        r#"SELECT pk.kind_id, p.name::text AS "name!" FROM place_kinds pk
           JOIN places p ON p.id = pk.place_id WHERE pk.user_id = $1 ORDER BY p.name"#,
        owner.id()
    )
    .fetch_all(pool)
    .await?;
    Ok(kinds
        .into_iter()
        .map(|kind| {
            let places = links
                .iter()
                .filter(|link| link.kind_id == kind.id)
                .map(|link| link.name.clone())
                .collect();
            (kind, places)
        })
        .collect())
}

// Make a place exactly these kinds (unknown ids, and other accounts',
// ignored), plus a new one by name, created unless a kind already has that
// name (ignoring case). On the caller's transaction, so it saves with the
// rest of the place or not at all.
pub async fn set_for_place(
    conn: &mut PgConnection,
    owner: Owner,
    place: i64,
    kinds: &[i64],
    new: Option<&str>,
) -> Result<(), Error> {
    sqlx::query!(
        "DELETE FROM place_kinds WHERE place_id = $1 AND user_id = $2",
        place,
        owner.id()
    )
    .execute(&mut *conn)
    .await?;
    sqlx::query!(
        "INSERT INTO place_kinds (user_id, place_id, kind_id)
         SELECT $1, $2, id FROM kinds WHERE user_id = $1 AND id = ANY($3) ON CONFLICT DO NOTHING",
        owner.id(),
        place,
        kinds
    )
    .execute(&mut *conn)
    .await?;
    if let Some(name) = new {
        sqlx::query!(
            "INSERT INTO kinds (user_id, name) VALUES ($1, $2::text) ON CONFLICT DO NOTHING",
            owner.id(),
            name
        )
        .execute(&mut *conn)
        .await?;
        sqlx::query!(
            "INSERT INTO place_kinds (user_id, place_id, kind_id)
             SELECT $1, $2, id FROM kinds WHERE user_id = $1 AND name = $3::text::citext
             ON CONFLICT DO NOTHING",
            owner.id(),
            place,
            name
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

pub(super) async fn find(pool: &Pool, owner: Owner, id: i64) -> Result<Option<String>, Error> {
    sqlx::query_scalar!(
        r#"SELECT name::text AS "name!" FROM kinds WHERE id = $1 AND user_id = $2"#,
        id,
        owner.id()
    )
    .fetch_optional(pool)
    .await
}

// False if it's gone.
pub(super) async fn rename(pool: &Pool, owner: Owner, id: i64, name: &str) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let saved = sqlx::query!(
        "UPDATE kinds SET name = $1::text::citext WHERE id = $2 AND user_id = $3",
        name,
        id,
        owner.id()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(saved.rows_affected() > 0)
}

// Places stop being it; its todos stay, without a kind (ON DELETE CASCADE
// and SET NULL (kind_id)).
pub(super) async fn remove(pool: &Pool, owner: Owner, id: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    sqlx::query!(
        "DELETE FROM kinds WHERE id = $1 AND user_id = $2",
        id,
        owner.id()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

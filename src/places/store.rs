// Places in the database.
use crate::db::{self, Error, Pool};
use crate::places::kinds;

use super::model::Place;

// Every place, by name (citext: ignoring case).
pub async fn all(pool: &Pool) -> Result<Vec<Place>, Error> {
    sqlx::query_as!(
        Place,
        r#"SELECT id, name::text AS "name!", address, lat, lon FROM places ORDER BY name, id"#
    )
    .fetch_all(pool)
    .await
}

pub async fn find(pool: &Pool, id: i64) -> Result<Option<Place>, Error> {
    sqlx::query_as!(
        Place,
        r#"SELECT id, name::text AS "name!", address, lat, lon FROM places WHERE id = $1"#,
        id
    )
    .fetch_optional(pool)
    .await
}

// The point found for `address` (or none), stored only if that's still
// the place's address: a lookup takes a while, and the address can change
// meanwhile, when the point is for the old one. Whether it was stored, or
// None if the place is gone.
pub(super) async fn set_point(
    pool: &Pool,
    id: i64,
    address: &str,
    point: Option<(f64, f64)>,
) -> Result<Option<bool>, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let saved = sqlx::query!(
        "UPDATE places SET lat = $1, lon = $2 WHERE id = $3 AND address = $4",
        point.map(|(lat, _)| lat),
        point.map(|(_, lon)| lon),
        id,
        address
    )
    .execute(&mut *tx)
    .await?;
    let found = saved.rows_affected() > 0
        || sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM places WHERE id = $1) AS "exists!""#,
            id
        )
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(found.then_some(saved.rows_affected() > 0))
}

// A new place; its id.
pub(super) async fn insert(pool: &Pool, name: &str, address: Option<&str>) -> Result<i64, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO places (name, address) VALUES ($1::text, $2) RETURNING id",
        name,
        address
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

// A place and its kinds saved together, or neither: whether it's still
// located (a new address forgets the old point; the right-hand sides read
// the row as it was), or None if it's gone.
pub(super) async fn update(
    pool: &Pool,
    id: i64,
    name: &str,
    address: Option<&str>,
    kinds: &[i64],
    new_kind: Option<&str>,
) -> Result<Option<bool>, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let saved = sqlx::query!(
        "UPDATE places SET name = $1::text, address = $2,
             lat = CASE WHEN address IS NOT DISTINCT FROM $2 THEN lat END,
             lon = CASE WHEN address IS NOT DISTINCT FROM $2 THEN lon END
         WHERE id = $3 RETURNING lat",
        name,
        address,
        id
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(saved) = saved else {
        return Ok(None);
    };
    kinds::set_for_place(&mut tx, id, kinds, new_kind).await?;
    tx.commit().await?;
    Ok(Some(saved.lat.is_some()))
}

// Its todos stay, placeless (ON DELETE SET NULL).
pub(super) async fn remove(pool: &Pool, id: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    sqlx::query!("DELETE FROM places WHERE id = $1", id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

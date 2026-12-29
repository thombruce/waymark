// Places in the database.

use sqlx::SqlitePool;

use super::model::Place;
use crate::places::kinds;

// Every place, by name.
pub async fn all(pool: &SqlitePool) -> Result<Vec<Place>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, name, address, lat, lon FROM places ORDER BY name COLLATE NOCASE, id",
    )
    .fetch_all(pool)
    .await
}

pub async fn find(pool: &SqlitePool, id: i64) -> Result<Option<Place>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, address, lat, lon FROM places WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

// False if the place is gone.
pub(super) async fn set_point(
    pool: &SqlitePool,
    id: i64,
    point: Option<(f64, f64)>,
) -> Result<bool, sqlx::Error> {
    sqlx::query("UPDATE places SET lat = ?, lon = ? WHERE id = ?")
        .bind(point.map(|(lat, _)| lat))
        .bind(point.map(|(_, lon)| lon))
        .bind(id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected() > 0)
}

// A new place; its id.
pub(super) async fn insert(
    pool: &SqlitePool,
    name: &str,
    address: Option<&str>,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("INSERT INTO places (name, address) VALUES (?, ?) RETURNING id")
        .bind(name)
        .bind(address)
        .fetch_one(pool)
        .await
}

// A place and its kinds saved together, or neither: whether it's still
// located (a new address forgets the old point; the right-hand sides read
// the row as it was), or None if it's gone.
pub(super) async fn update(
    pool: &SqlitePool,
    id: i64,
    name: &str,
    address: Option<&str>,
    kinds: &[i64],
    new_kind: Option<&str>,
) -> Result<Option<bool>, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let lat: Option<Option<f64>> = sqlx::query_scalar(
        "UPDATE places SET name = ?1, address = ?2,
             lat = CASE WHEN address IS ?2 THEN lat END,
             lon = CASE WHEN address IS ?2 THEN lon END
         WHERE id = ?3 RETURNING lat",
    )
    .bind(name)
    .bind(address)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(lat) = lat else {
        return Ok(None);
    };
    kinds::set_for_place(&mut tx, id, kinds, new_kind).await?;
    tx.commit().await?;
    Ok(Some(lat.is_some()))
}

// Its todos stay, placeless (ON DELETE SET NULL).
pub(super) async fn remove(pool: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM places WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map(drop)
}

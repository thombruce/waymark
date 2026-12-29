// Kinds in the database, and places' links to them.
use sqlx::{SqliteConnection, SqlitePool};

use super::model::Kind;

// Every kind, by name.
pub async fn all(pool: &SqlitePool) -> Result<Vec<Kind>, sqlx::Error> {
    sqlx::query_as("SELECT id, name FROM kinds ORDER BY name COLLATE NOCASE, id")
        .fetch_all(pool)
        .await
}

// The names of the kinds a place is.
pub async fn names_of(pool: &SqlitePool, place: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT k.name FROM kinds k JOIN place_kinds pk ON pk.kind_id = k.id
         WHERE pk.place_id = ? ORDER BY k.name COLLATE NOCASE",
    )
    .bind(place)
    .fetch_all(pool)
    .await
}

// The kinds a place is.
pub async fn of_place(pool: &SqlitePool, place: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT kind_id FROM place_kinds WHERE place_id = ?")
        .bind(place)
        .fetch_all(pool)
        .await
}

// Each kind with the names of the places that are it (none, for a kind no
// place is yet).
pub async fn with_places(pool: &SqlitePool) -> Result<Vec<(Kind, Vec<String>)>, sqlx::Error> {
    let kinds = all(pool).await?;
    let links: Vec<(i64, String)> = sqlx::query_as(
        "SELECT pk.kind_id, p.name FROM place_kinds pk JOIN places p ON p.id = pk.place_id
         ORDER BY p.name COLLATE NOCASE",
    )
    .fetch_all(pool)
    .await?;
    Ok(kinds
        .into_iter()
        .map(|kind| {
            let places = links
                .iter()
                .filter(|(id, _)| *id == kind.id)
                .map(|(_, name)| name.clone())
                .collect();
            (kind, places)
        })
        .collect())
}

// Make a place exactly these kinds (unknown ids ignored), plus a new one by
// name, created unless a kind already has that name (ignoring case). On the
// caller's transaction, so it saves with the rest of the place or not at all.
pub async fn set_for_place(
    tx: &mut SqliteConnection,
    place: i64,
    kinds: &[i64],
    new: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM place_kinds WHERE place_id = ?")
        .bind(place)
        .execute(&mut *tx)
        .await?;
    for kind in kinds {
        sqlx::query(
            "INSERT OR IGNORE INTO place_kinds (place_id, kind_id) SELECT ?, id FROM kinds WHERE id = ?",
        )
        .bind(place)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(name) = new {
        sqlx::query("INSERT INTO kinds (name) VALUES (?) ON CONFLICT DO NOTHING")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO place_kinds (place_id, kind_id)
             SELECT ?, id FROM kinds WHERE name = ? COLLATE NOCASE",
        )
        .bind(place)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

pub(super) async fn find(pool: &SqlitePool, id: i64) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT name FROM kinds WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

// False if it's gone.
pub(super) async fn rename(pool: &SqlitePool, id: i64, name: &str) -> Result<bool, sqlx::Error> {
    let done = sqlx::query("UPDATE kinds SET name = ? WHERE id = ?")
        .bind(name)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

// Places stop being it; its todos stay, without a kind (ON DELETE CASCADE
// and SET NULL).
pub(super) async fn remove(pool: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM kinds WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map(drop)
}

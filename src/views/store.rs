// Saved views in the database.
use sqlx::{SqliteConnection, SqlitePool};
use time::Date;

use super::model::Checked;
use super::model::View;
use crate::dates;
use crate::todos;

pub(super) async fn find(pool: &SqlitePool, id: i64) -> Result<Option<View>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, due, done FROM views WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

// A view's tags' names, by name.
pub(super) async fn tag_names(pool: &SqlitePool, view: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT g.name FROM view_tags vt JOIN tags g ON g.id = vt.tag_id
         WHERE vt.view_id = ? ORDER BY g.name COLLATE NOCASE",
    )
    .bind(view)
    .fetch_all(pool)
    .await
}

// ponytail: nothing deletes tags yet. When something does, it must deal
// with views using them first (refuse, or say so): `view_tags` cascades, so
// a view whose tags all go would quietly show everything.
// A view's tags, made exactly these.
async fn set_tags(conn: &mut SqliteConnection, view: i64, tags: &[i64]) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM view_tags WHERE view_id = ?")
        .bind(view)
        .execute(&mut *conn)
        .await?;
    for tag in tags {
        sqlx::query("INSERT OR IGNORE INTO view_tags (view_id, tag_id) VALUES (?, ?)")
            .bind(view)
            .bind(tag)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

// The view's todos, as its filter says, today.
pub(super) async fn todos_of(
    pool: &SqlitePool,
    view: &View,
) -> Result<Vec<todos::Todo>, sqlx::Error> {
    let today = dates::today();
    let week_end = Date::from_julian_day(today.to_julian_day().saturating_add(7)).unwrap_or(today);
    todos::in_view(pool, view.id, &view.due, &view.done, today, week_end).await
}

// Every view with its tags' names, by name.
pub(super) async fn all(pool: &SqlitePool) -> Result<Vec<(View, Vec<String>)>, sqlx::Error> {
    let views: Vec<View> =
        sqlx::query_as("SELECT id, name, due, done FROM views ORDER BY name COLLATE NOCASE, id")
            .fetch_all(pool)
            .await?;
    let mut listed = Vec::new();
    for view in views {
        let tags = tag_names(pool, view.id).await?;
        listed.push((view, tags));
    }
    Ok(listed)
}

// A new view and its tags, in one transaction; its id.
pub(super) async fn insert(pool: &SqlitePool, checked: &Checked) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let id: i64 =
        sqlx::query_scalar("INSERT INTO views (name, due, done) VALUES (?, ?, ?) RETURNING id")
            .bind(&checked.name)
            .bind(checked.due)
            .bind(checked.done)
            .fetch_one(&mut *tx)
            .await?;
    set_tags(&mut tx, id, &checked.tags).await?;
    tx.commit().await?;
    Ok(id)
}

// A view and its tags saved, in one transaction; false if it's gone.
pub(super) async fn update(
    pool: &SqlitePool,
    id: i64,
    checked: &Checked,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let updated = sqlx::query("UPDATE views SET name = ?, due = ?, done = ? WHERE id = ?")
        .bind(&checked.name)
        .bind(checked.due)
        .bind(checked.done)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if updated.rows_affected() == 0 {
        return Ok(false);
    }
    set_tags(&mut tx, id, &checked.tags).await?;
    tx.commit().await?;
    Ok(true)
}

pub(super) async fn remove(pool: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM views WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map(drop)
}

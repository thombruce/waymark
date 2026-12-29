// Saved views in the database.
use sqlx::PgConnection;
use time::Date;

use super::model::{Checked, View};
use crate::dates;
use crate::db::{self, Error, Pool};
use crate::todos;

pub(super) async fn find(pool: &Pool, id: i64) -> Result<Option<View>, Error> {
    sqlx::query_as!(
        View,
        r#"SELECT id, name::text AS "name!", due, done FROM views WHERE id = $1"#,
        id
    )
    .fetch_optional(pool)
    .await
}

// A view's tags' names, by name.
pub(super) async fn tag_names(pool: &Pool, view: i64) -> Result<Vec<String>, Error> {
    sqlx::query_scalar!(
        r#"SELECT g.name::text AS "name!" FROM view_tags vt JOIN tags g ON g.id = vt.tag_id
           WHERE vt.view_id = $1 ORDER BY g.name"#,
        view
    )
    .fetch_all(pool)
    .await
}

// ponytail: nothing deletes tags yet. When something does, it must deal
// with views using them first (refuse, or say so): `view_tags` cascades, so
// a view whose tags all go would quietly show everything.
// A view's tags, made exactly these.
async fn set_tags(conn: &mut PgConnection, view: i64, tags: &[i64]) -> Result<(), Error> {
    sqlx::query!("DELETE FROM view_tags WHERE view_id = $1", view)
        .execute(&mut *conn)
        .await?;
    sqlx::query!(
        "INSERT INTO view_tags (view_id, tag_id) SELECT $1, tag FROM UNNEST($2::bigint[]) AS tag
         ON CONFLICT DO NOTHING",
        view,
        tags
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

// The view's todos, as its filter says, today.
pub(super) async fn todos_of(pool: &Pool, view: &View) -> Result<Vec<todos::Todo>, Error> {
    let today = dates::today();
    let week_end = Date::from_julian_day(today.to_julian_day().saturating_add(7)).unwrap_or(today);
    todos::in_view(pool, view.id, &view.due, &view.done, today, week_end).await
}

// Every view with its tags' names, by name.
pub(super) async fn all(pool: &Pool) -> Result<Vec<(View, Vec<String>)>, Error> {
    let views = sqlx::query_as!(
        View,
        r#"SELECT id, name::text AS "name!", due, done FROM views ORDER BY name, id"#
    )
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
pub(super) async fn insert(pool: &Pool, checked: &Checked) -> Result<i64, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO views (name, due, done) VALUES ($1::text, $2, $3) RETURNING id",
        checked.name,
        checked.due,
        checked.done
    )
    .fetch_one(&mut *tx)
    .await?;
    set_tags(&mut tx, id, &checked.tags).await?;
    tx.commit().await?;
    Ok(id)
}

// A view and its tags saved, in one transaction; false if it's gone.
pub(super) async fn update(pool: &Pool, id: i64, checked: &Checked) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let saved = sqlx::query!(
        "UPDATE views SET name = $1::text, due = $2, done = $3 WHERE id = $4",
        checked.name,
        checked.due,
        checked.done,
        id
    )
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return Ok(false);
    }
    set_tags(&mut tx, id, &checked.tags).await?;
    tx.commit().await?;
    Ok(true)
}

pub(super) async fn remove(pool: &Pool, id: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    sqlx::query!("DELETE FROM views WHERE id = $1", id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

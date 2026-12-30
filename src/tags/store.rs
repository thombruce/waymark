// Tags in the database.
use sqlx::PgConnection;

use crate::db::{Error, Pool};

// Give a todo these tags (as well as any it has), creating new ones (or
// reusing one by name: names are citext, so ignoring case). On the
// caller's transaction, under its write lock.
pub async fn add(conn: &mut PgConnection, todo: i64, tags: &[String]) -> Result<(), Error> {
    for tag in tags {
        sqlx::query!(
            "INSERT INTO tags (name) VALUES ($1::text) ON CONFLICT DO NOTHING",
            tag
        )
        .execute(&mut *conn)
        .await?;
        sqlx::query!(
            "INSERT INTO todo_tags (todo_id, tag_id)
             SELECT $1, id FROM tags WHERE name = $2::text::citext ON CONFLICT DO NOTHING",
            todo,
            tag
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

// Make a todo's tags exactly these.
pub async fn set(conn: &mut PgConnection, todo: i64, tags: &[String]) -> Result<(), Error> {
    sqlx::query!("DELETE FROM todo_tags WHERE todo_id = $1", todo)
        .execute(&mut *conn)
        .await?;
    add(conn, todo, tags).await
}

// A tag by name (ignoring case): its id and name as stored. None, without
// asking, for a name no tag can have (from a URL, say: one with a NUL,
// which Postgres would refuse, or a space).
pub async fn find(pool: &Pool, name: &str) -> Result<Option<(i64, String)>, Error> {
    if super::model::name(name) != Some(name) {
        return Ok(None);
    }
    let found = sqlx::query!(
        r#"SELECT id, name::text AS "name!" FROM tags WHERE name = $1::text::citext"#,
        name
    )
    .fetch_optional(pool)
    .await?;
    Ok(found.map(|tag| (tag.id, tag.name)))
}
